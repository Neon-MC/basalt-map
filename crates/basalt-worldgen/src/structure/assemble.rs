//! BDS's newer jigsaw assembler (sub_D2AB0E0), which ancient cities and bastions share,
//! written from Helix's structure/assemble.go: pieces expanded first in, first out, each one's
//! jigsaws shuffled, the pool (or at the last depth only its fallback) tried, free space kept
//! per nesting level.

use std::sync::Arc;

use super::jigsaw::{Element, JigsawData, Piece, Pool};
use super::{BlockBox, Jigsaw, Prepared, Templates, jigsaw_step, opposite, shuffle, template_box};
use crate::rand::Mt;

/// The free space of one nesting level: a piece must lie inside one of `inside` and touch
/// none of `outside`.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    pub inside: Vec<BlockBox>,
    pub outside: Vec<BlockBox>,
}

impl Shape {
    fn fits(&self, bounds: &BlockBox) -> bool {
        self.inside.iter().any(|b| bounds.inside(b))
            && !self.outside.iter().any(|b| bounds.intersects(b))
    }
}

pub struct Assembly<'a> {
    pub templates: &'a Templates,
    pub data: &'a JigsawData,
    pub max_depth: usize,
    pub random: &'a mut Mt,
    pub shapes: Vec<Shape>,
    pub pieces: Vec<Arc<Piece>>,
    /// Placed pieces waiting for their jigsaws, by index into `pieces`, with their nesting level.
    pub queue: Vec<(usize, usize)>,
    /// The stand-in every feature element places: one block with one jigsaw facing down.
    pub feature: Arc<Prepared>,
}

/// The box around every piece.
pub fn pieces_box(pieces: &[Arc<Piece>]) -> BlockBox {
    pieces.iter().skip(1).fold(pieces[0].bounds, |b, p| b.union(&p.bounds))
}

impl Assembly<'_> {
    /// Expands the queued pieces first in, first out.
    pub fn run(&mut self) {
        let mut i = 0;
        while i < self.queue.len() {
            let (piece, shape) = self.queue[i];
            self.expand(piece, shape);
            i += 1;
        }
    }

    fn pool(&self, name: &str) -> Option<Arc<Pool>> {
        self.data.pools.get(name).cloned()
    }

    fn expand(&mut self, index: usize, shape: usize) {
        let piece = self.pieces[index].clone();
        if piece.depth > self.max_depth {
            return;
        }
        let mut jigsaws = piece.placed_jigsaws();
        shuffle(&mut jigsaws, self.random);
        // BDS then sorts by selection priority; city jigsaws have none.
        for j in &jigsaws {
            let Some(pool) = self.pool(&j.pool).filter(|p| !p.entries.is_empty()) else { continue };
            let fallback = self.pool(&pool.fallback).filter(|p| !p.entries.is_empty());
            if piece.depth != self.max_depth && self.fit(&piece, shape, j, &pool) {
                continue;
            }
            if let Some(fallback) = fallback {
                self.fit(&piece, shape, j, &fallback);
            }
        }
    }

    fn template(&self, element: &Element) -> Option<Arc<Prepared>> {
        if !element.feature.is_empty() {
            return Some(self.feature.clone());
        }
        self.templates.get(&element.template)
    }

    /// Attaches the first element of `pool` that fits to jigsaw `j` of a queued piece.
    fn fit(&mut self, parent: &Piece, shape: usize, j: &Jigsaw, pool: &Pool) -> bool {
        let candidates = pool.weighted_shuffle(self.random);
        let step = jigsaw_step(&j.facing);
        let target = [j.pos[0] + step[0], j.pos[1] + step[1], j.pos[2] + step[2]];
        let inside = parent.bounds.contains(target);
        let want = opposite(&j.facing);
        for element in candidates {
            // BDS stops at an empty element.
            if element.is_empty() {
                return true;
            }
            let template = self.template(&element);
            let mut rotations = [1u8, 2, 3, 0];
            shuffle(&mut rotations, self.random);
            // A template missing from BDS's files (two bastion stables) has no jigsaws: its
            // turns are shuffled and nothing fits.
            let Some(template) = template else { continue };
            for rotation in rotations {
                let mut joints = template.joints(rotation);
                shuffle(&mut joints, self.random);
                for cj in joints {
                    // The fronts must face; an aligned vertical joint must also keep its top
                    // (sub_C556580).
                    if cj.facing != want || cj.jigsaw.name != j.target {
                        continue;
                    }
                    if (j.facing == "up" || j.facing == "down") && j.aligned && cj.top != j.top {
                        continue;
                    }
                    // A piece joined inside its parent goes into the next nesting level, whose
                    // space grows by the parent's box.
                    let mut level = shape;
                    if inside {
                        level += 1;
                        if level < self.shapes.len() {
                            self.shapes[level].inside.push(parent.bounds);
                        } else {
                            self.shapes
                                .push(Shape { inside: vec![parent.bounds], outside: Vec::new() });
                        }
                    }
                    let pos = [target[0] - cj.pos[0], target[1] - cj.pos[1], target[2] - cj.pos[2]];
                    let bounds = template_box(template.template.size, pos, rotation);
                    if !self.shapes[level].fits(&bounds) {
                        continue;
                    }
                    self.shapes[level].outside.push(bounds);
                    let mut candidate =
                        Piece::new(element.clone(), template.clone(), [0; 3], rotation);
                    candidate.pos = pos;
                    candidate.bounds = bounds;
                    candidate.depth = parent.depth + 1;
                    // The joining jigsaw's height in the piece is its ground.
                    candidate.ground = cj.pos[1];
                    self.pieces.push(Arc::new(candidate));
                    self.queue.push((self.pieces.len() - 1, level));
                    return true;
                }
            }
        }
        false
    }
}
