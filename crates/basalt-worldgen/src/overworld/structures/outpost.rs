//! Pillager outposts, written from Helix's overworld/outpost.go (BDS 1.26.52
//! PillagerOutpostFeature: sub_4E82040, chunk test sub_4E83110, start sub_4E83390;
//! PillagerOutpostPiece: sub_4E84580, postProcess sub_4E84CE0, markers sub_4E85170). Bedrock
//! builds outposts from template pieces, not jigsaw pools: the watchtower at the start chunk's
//! corner with its overgrown overlay at integrity 0.05, and four feature spots around it, each
//! kept 9 times in 10.
//!
//! Bedrock differs from Java: there's no check for nearby villages, and a piece's height comes
//! from five height map samples, the lowest raised to sea level.

use std::sync::Arc;

use super::ocean::MAIN_REACH;
use super::{Build, Structures, Target, Terrain};
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::Mt;
use crate::structure::{
    BlockBox, Grid, Mirror, MobSpawn, population_seed, region_seed, rotate_pos,
};

/// The triangular spread (sub_4E83110).
pub(super) const GRID: Grid = Grid { spacing: 80, separation: 24, salt: 165_745_296 };

/// The biomes an outpost starts in (sub_4E82040).
pub(super) const BIOMES: [&str; 16] = [
    "plains",
    "sunflower_plains",
    "savanna",
    "ice_plains",
    "taiga",
    "taiga_hills",
    "cold_taiga",
    "cold_taiga_hills",
    "desert",
    "meadow",
    "frozen_peaks",
    "jagged_peaks",
    "stony_peaks",
    "snowy_slopes",
    "cherry_grove",
    "grove",
];

/// The feature templates in BDS's order (off_EE8E5B8).
const FEATURES: [&str; 7] = [
    "feature_cage1",
    "feature_cage2",
    "feature_cage_with_allays",
    "feature_logs",
    "feature_targets",
    "feature_tent1",
    "feature_tent2",
];

/// One template of an outpost.
#[derive(Debug, Clone)]
pub(super) struct OutpostPiece {
    path: String,
    x: i32,
    z: i32,
    rotation: u8,
    integrity: f32,
    feature: bool,
}

impl Structures {
    pub(super) fn is_outpost_chunk(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> bool {
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        if GRID.triangular(self.seed, rx, rz) != (chunk_x, chunk_z) {
            return false;
        }
        let biome =
            t.biome_at(chunk_x * 16 + 8, t.structure_y(chunk_x, chunk_z, 1), chunk_z * 16 + 8);
        self.outpost_biomes.get(usize::from(biome)).copied().unwrap_or(false)
    }

    /// The pieces of the outpost starting in a chunk (sub_4E83390), worked out once.
    fn outpost_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Arc<Vec<OutpostPiece>> {
        self.outposts.get((chunk_x, chunk_z), super::START_CACHE, || {
            if !self.is_outpost_chunk(t, chunk_x, chunk_z) {
                return Vec::new();
            }
            // The start continues the region's random after the spread draws, as villages do.
            let (rx, rz) = GRID.region(chunk_x, chunk_z);
            let mut random = Mt::new(region_seed(self.seed, GRID.salt, rx, rz));
            for _ in 0..4 {
                random.int_n(GRID.spacing - GRID.separation);
            }
            let rotation = random.int_n(4) as u8;
            let (x, z) = (chunk_x * 16, chunk_z * 16);
            let piece = |path: &str, x, z, rotation, integrity, feature| OutpostPiece {
                path: format!("pillageroutpost/{path}"),
                x,
                z,
                rotation,
                integrity,
                feature,
            };
            let mut pieces = vec![
                piece("watchtower", x, z, rotation, 1.0, false),
                piece("watchtower_overgrown", x, z, rotation, 0.05, false),
            ];
            // The spots are measured from 8 inside the turned tower's corner.
            let r = usize::from(rotation);
            let mx = x.min(x + MAIN_REACH[r][0]) + 8;
            let mz = z.min(z + MAIN_REACH[r][1]) + 8;
            let mut spots = [[0; 2]; 4];
            for (spot, [sx, sz]) in
                spots.iter_mut().zip([[12, 12], [-20, 12], [12, -20], [-20, -20]])
            {
                let a = random.int_n(8);
                let b = random.int_n(8);
                *spot = [a + sx, b + sz];
            }
            for [sx, sz] in spots {
                if random.float() >= 0.9 {
                    continue;
                }
                let turn = random.int_n(4) as u8;
                let name = FEATURES[random.int_n(FEATURES.len() as i32) as usize];
                pieces.push(piece(name, mx + sx, mz + sz, turn, 1.0, true));
            }
            pieces
        })
    }

    /// The columns of a piece's box: BDS's box spans the template's full size from the corner,
    /// a block past the template on its far sides (the samples sub_536F1C0 read under gdb).
    fn outpost_area(&self, piece: &OutpostPiece) -> Option<BlockBox> {
        let prepared = self.templates.get(&piece.path)?;
        let [sx, _, sz] = prepared.template.size;
        let far = rotate_pos([sx, 0, sz], piece.rotation);
        Some(BlockBox::new(
            [piece.x, MIN_Y, piece.z],
            [piece.x + far[0], MAX_Y - 1, piece.z + far[2]],
        ))
    }

    /// A piece's bottom (sub_4E84CE0), `None` when a feature isn't placed: from five height map
    /// samples (the middle and the edge middles), the lowest raised to sea level. The tower sits
    /// between the highest and lowest, or 4 under the highest when they're 9 or more apart; a
    /// feature at its middle, only when they're within 8 and nothing liquid is under the samples
    /// at BDS's placeholder height.
    fn outpost_y(&self, t: &Terrain<'_>, piece: &OutpostPiece, b: BlockBox) -> Option<i32> {
        let (hw, hd) = ((b.max[0] - b.min[0] + 1) / 2, (b.max[2] - b.min[2] + 1) / 2);
        let samples = [
            [b.min[0] + hw, b.min[2] + hd],
            [b.min[0] + 2 * hw, b.min[2] + hd],
            [b.min[0] + hw, b.min[2] + 2 * hd],
            [b.min[0], b.min[2] + hd],
            [b.min[0] + hw, b.min[2]],
        ];
        let heights = samples.map(|[x, z]| self.opaque_top(t, x, z));
        let mut lo = *heights.iter().min()?;
        let hi = *heights.iter().max()?;
        lo = lo.max(SEA_LEVEL);
        if piece.feature {
            if samples.iter().any(|&[x, z]| self.liquid(t.raw_block(x, 89, z))) {
                return None;
            }
            return (hi - lo <= 8).then_some(heights[0]);
        }
        Some(if hi - lo < 9 { (hi + lo) / 2 } else { hi - 4 })
    }

    /// The y above a column's highest block that is not air and blocks all light.
    fn opaque_top(&self, t: &Terrain<'_>, x: i32, z: i32) -> i32 {
        let top = (MIN_Y..MAX_Y).rev().find(|&y| {
            let block = t.raw_block(x, y, z);
            block != self.world.air && self.registry.light_dampening(block) >= 15
        });
        top.map_or(MIN_Y, |y| y + 1)
    }

    /// Writes the outposts with a piece in a chunk. Pieces reach at most 3 chunks from the start.
    pub(super) fn place_outposts(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let (rx0, rz0) = GRID.region(chunk_x - 3, chunk_z - 3);
        let (rx1, rz1) = GRID.region(chunk_x + 3, chunk_z + 3);
        let mut random = None;
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.triangular(self.seed, rx, rz);
                if (sx - chunk_x).abs() > 3 || (sz - chunk_z).abs() > 3 {
                    continue;
                }
                let pieces = self.outpost_at(t, sx, sz);
                if !pieces
                    .iter()
                    .any(|p| self.outpost_area(p).is_some_and(|a| a.intersects(&chunk)))
                {
                    continue;
                }
                // The chunk's random rolls the allays and the chest seed.
                let state = random
                    .get_or_insert_with(|| Mt::new(population_seed(self.seed, chunk_x, chunk_z)));
                let mut b = self.build(target, chunk_x, chunk_z);
                b.random = state.clone();
                let placed: Vec<BlockBox> =
                    pieces.iter().filter_map(|p| b.outpost_piece(t, p)).collect();
                b.outpost_foundations(&placed);
                *state = b.random.clone();
            }
        }
    }
}

impl Build<'_> {
    /// One outpost template into the chunk, then its markers. The piece's box at its height,
    /// `None` when it isn't placed.
    fn outpost_piece(&mut self, t: &Terrain<'_>, piece: &OutpostPiece) -> Option<BlockBox> {
        let s = self.s;
        let mut area = s.outpost_area(piece)?;
        if !area.intersects(&self.bounds) {
            return None;
        }
        let prepared = s.templates.get(&piece.path)?;
        let y0 = s.outpost_y(t, piece, area)?;
        (area.min[1], area.max[1]) = (y0, y0 + prepared.template.size[1] - 1);
        let states = s.templates.states(&prepared, piece.rotation, Mirror::None);
        let mut integrity =
            Mt::new(population_seed(s.seed, self.bounds.min[0] >> 4, self.bounds.min[2] >> 4));
        let mut markers = Vec::new();
        for block in &prepared.template.blocks {
            let name = prepared.template.palette[block.state].name.as_str();
            let r = rotate_pos(block.pos, piece.rotation);
            let pos = [piece.x + r[0], y0 + r[1], piece.z + r[2]];
            match name {
                "minecraft:structure_block" => {
                    if let Some(marker) = block.text("metadata").filter(|m| !m.is_empty()) {
                        markers.push((pos, marker.to_string()));
                    }
                    continue;
                }
                "minecraft:jigsaw" | "minecraft:structure_void" => continue,
                _ => {}
            }
            if piece.integrity < 1.0
                && f64::from(piece.integrity)
                    < f64::from(integrity.next_u32()) * (1.0 / 4_294_967_296.0)
            {
                continue;
            }
            let Some(converted) = states[block.state] else { continue };
            if !self.bounds.contains(pos) || !self.set_world(pos, converted.id) {
                continue;
            }
            self.drop_entity(pos);
            if converted.water && s.registry.holds_liquid(converted.id) {
                self.set_water(pos);
            }
            if let Some(kind) =
                crate::structure::convert::entity_for(&s.registry, converted.id, name)
            {
                self.push_entity(pos, kind);
            }
        }
        for (pos, marker) in markers {
            if !self.bounds.contains(pos) {
                continue;
            }
            match marker.as_str() {
                "cage" | "pillager" | "captain" => {
                    if self.set_world(pos, s.world.air) {
                        self.drop_entity(pos);
                    }
                    // The cage holds an iron golem, the captain is a pillager spawned as one.
                    let (mob, event) = match marker.as_str() {
                        "cage" => ("minecraft:iron_golem", "minecraft:entity_spawned"),
                        "captain" => ("minecraft:pillager", "minecraft:spawn_as_illager_captain"),
                        _ => ("minecraft:pillager", "minecraft:entity_spawned"),
                    };
                    self.base.mobs.push(MobSpawn::at(pos, mob, event, "structure"));
                }
                "Group of Allays" => {
                    if self.set_world(pos, s.world.air) {
                        self.drop_entity(pos);
                    }
                    for _ in 0..self.random.int_n(3) + 1 {
                        self.base.mobs.push(MobSpawn::at(
                            pos,
                            "minecraft:allay",
                            "minecraft:entity_spawned",
                            "structure",
                        ));
                    }
                }
                "topChest" => {
                    let chest = [pos[0], pos[1] - 1, pos[2]];
                    if s.name(self.at(chest)) != "minecraft:chest" {
                        continue;
                    }
                    for entity in self.base.entities.iter_mut().filter(|e| e.position == chest) {
                        let loot_seed = (self.random.next_u32() >> 1) as i32;
                        entity.kind = entity
                            .kind
                            .with_loot("loot_tables/chests/pillager_outpost.json", loot_seed);
                    }
                }
                _ => {}
            }
        }
        Some(area)
    }

    /// Extends the bottom of an outpost's placed pieces down to the ground, after all its pieces
    /// (PillagerOutpostStart postProcess, 1.26.60 sub_536E8D0): under each column of a piece's
    /// bottom layer whose block isn't air or leaves, the air and liquid below is filled with
    /// that block when it's solid and cobblestone otherwise, stopping once y 2 is filled.
    fn outpost_foundations(&mut self, placed: &[BlockBox]) {
        let s = self.s;
        for b in placed {
            let y0 = b.min[1];
            for x in b.min[0]..=b.max[0] {
                for z in b.min[2]..=b.max[2] {
                    if !self.bounds.contains([x, y0, z]) {
                        continue;
                    }
                    let bottom = self.at([x, y0, z]);
                    if bottom == s.world.air || s.registry.has_tag(bottom, "leaves") {
                        continue;
                    }
                    let fill = if s.solid(bottom) { bottom } else { s.world.cobblestone };
                    for y in (2..y0).rev() {
                        let current = self.at([x, y, z]);
                        if current != s.world.air && !s.liquid(current) {
                            break;
                        }
                        self.set_world([x, y, z], fill);
                    }
                }
            }
        }
    }
}

impl Structures {
    /// The boxes of the pillager outposts reaching a chunk: each piece as BDS's legacy
    /// templates box it, at its height.
    /// Each piece's own box, as BDS's getGeneratedStructures tests them: a placed piece from its
    /// bottom to a block over its top, and a feature left out (its spot uneven or wet) from sea
    /// level to the top of the world.
    pub(super) fn outpost_piece_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = GRID.region(chunk_x - 3, chunk_z - 3);
        let (rx1, rz1) = GRID.region(chunk_x + 3, chunk_z + 3);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.triangular(self.seed, rx, rz);
                for p in self.outpost_at(t, sx, sz).iter() {
                    let Some(area) = self.outpost_area(p) else { continue };
                    let Some(prepared) = self.templates.get(&p.path) else { continue };
                    match self.outpost_y(t, p, area) {
                        Some(y) => {
                            // A legacy template's box is a block bigger than it on every axis.
                            let top = y + prepared.template.size[1];
                            let min = [area.min[0], y, area.min[2]];
                            f(&BlockBox::new(min, [area.max[0], top, area.max[2]]));
                        }
                        // A piece's box starts at sea level, to be moved onto the ground
                        // when it's placed.
                        None => f(&BlockBox::new([area.min[0], SEA_LEVEL, area.min[2]], area.max)),
                    }
                }
            }
        }
    }

    /// The watchtower's box of every outpost near a chunk, the only outpost piece BDS gives a
    /// spawn area (the overgrown overlay shares it; cages, tents, logs and targets get none).
    pub(super) fn outpost_towers(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32, f: &mut dyn FnMut(&BlockBox)) {
        let (rx0, rz0) = GRID.region(chunk_x - 3, chunk_z - 3);
        let (rx1, rz1) = GRID.region(chunk_x + 3, chunk_z + 3);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.triangular(self.seed, rx, rz);
                let pieces = self.outpost_at(t, sx, sz);
                let Some(tower) = pieces.first() else { continue };
                let Some(area) = self.outpost_area(tower) else { continue };
                let Some(prepared) = self.templates.get(&tower.path) else { continue };
                let Some(y) = self.outpost_y(t, tower, area) else { continue };
                let top = y + prepared.template.size[1] - 1;
                f(&BlockBox::new([area.min[0], y, area.min[2]], [area.max[0], top, area.max[2]]));
            }
        }
    }

    pub(super) fn outpost_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = GRID.region(chunk_x - 3, chunk_z - 3);
        let (rx1, rz1) = GRID.region(chunk_x + 3, chunk_z + 3);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.triangular(self.seed, rx, rz);
                // As `place_outposts`: a start further can't reach the chunk.
                if (sx - chunk_x).abs() > 3 || (sz - chunk_z).abs() > 3 {
                    continue;
                }
                let pieces = self.outpost_at(t, sx, sz);
                let mut all: Option<BlockBox> = None;
                for p in pieces.iter() {
                    let Some(area) = self.outpost_area(p) else { continue };
                    let Some(y) = self.outpost_y(t, p, area) else { continue };
                    let Some(prepared) = self.templates.get(&p.path) else { continue };
                    let top = y + prepared.template.size[1] - 1;
                    let b = BlockBox::new(
                        [area.min[0], y, area.min[2]],
                        [area.max[0], top, area.max[2]],
                    );
                    all = Some(all.map_or(b, |a| a.union(&b)));
                }
                if let Some(b) = all {
                    f(&b);
                }
            }
        }
    }
}
