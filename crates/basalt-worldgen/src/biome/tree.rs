//! Finds the climate box nearest a point. Ties go to whichever box the search meets first, so
//! the tree's shape decides real biome borders and its build order has to stay exact.

use std::cmp::Ordering;
use std::sync::Arc;

use super::params::{Entry, Param, Space};

const CHILDREN_PER_NODE: usize = 6;
const AXES: usize = 7;

#[derive(Debug)]
struct Node {
    space: Space,
    children: Vec<Arc<Node>>,
    biome: Option<&'static str>,
}

impl Node {
    fn branch(children: Vec<Arc<Node>>) -> Arc<Self> {
        let mut space = [Param { min: i64::MAX, max: i64::MIN }; AXES];
        for child in &children {
            for (bound, axis) in space.iter_mut().zip(&child.space) {
                bound.min = bound.min.min(axis.min);
                bound.max = bound.max.max(axis.max);
            }
        }
        Arc::new(Self { space, children, biome: None })
    }

    fn is_leaf(&self) -> bool {
        self.biome.is_some()
    }
}

fn center(param: Param) -> i64 {
    (param.min + param.max) / 2
}

fn center_sum(node: &Node) -> i64 {
    node.space.iter().map(|&param| center(param).abs()).sum()
}

fn box_cost(space: &Space) -> i64 {
    space.iter().map(|param| (param.max - param.min).abs()).sum()
}

/// Orders by the centre of `axis`, then the following axes in turn.
fn compare(a: &Node, b: &Node, axis: usize, absolute: bool) -> Ordering {
    let key = |node: &Node, axis: usize| {
        let value = center(node.space[axis]);
        if absolute { value.abs() } else { value }
    };
    (0..AXES)
        .map(|offset| (axis + offset) % AXES)
        .map(|axis| key(a, axis).cmp(&key(b, axis)))
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal)
}

fn bucketize(nodes: &[Arc<Node>]) -> Vec<Arc<Node>> {
    let base = CHILDREN_PER_NODE as f64;
    let exponent = ((nodes.len() as f64 - 0.01).ln() / base.ln()).floor();
    let size = (base.powf(exponent) as usize).max(1);
    nodes.chunks(size).map(|chunk| Node::branch(chunk.to_vec())).collect()
}

fn build(mut children: Vec<Arc<Node>>) -> Arc<Node> {
    if children.len() == 1 {
        return children.remove(0);
    }
    if children.len() <= CHILDREN_PER_NODE {
        children.sort_by_key(|child| center_sum(child));
        return Node::branch(children);
    }

    let mut best: Option<(i64, usize, Vec<Arc<Node>>)> = None;
    for axis in 0..AXES {
        children.sort_by(|a, b| compare(a, b, axis, false));
        let buckets = bucketize(&children);
        let cost = buckets.iter().map(|bucket| box_cost(&bucket.space)).sum();
        if best.as_ref().is_none_or(|(lowest, ..)| *lowest > cost) {
            best = Some((cost, axis, buckets));
        }
    }
    let (_, axis, mut buckets) = best.expect("there are always axes to try");
    buckets.sort_by(|a, b| compare(a, b, axis, true));
    Node::branch(buckets.into_iter().map(|bucket| build(bucket.children.clone())).collect())
}

fn distance(space: &Space, target: &[i64; AXES]) -> i64 {
    space
        .iter()
        .zip(target)
        .map(|(param, &value)| {
            let error = (value - param.max).max(param.min - value).max(0);
            error * error
        })
        .sum()
}

fn search<'a>(
    node: &'a Node,
    target: &[i64; AXES],
    mut best: Option<&'a Node>,
    mut best_distance: i64,
) -> (Option<&'a Node>, i64) {
    if node.is_leaf() {
        return (Some(node), distance(&node.space, target));
    }
    for child in &node.children {
        let to_child = distance(&child.space, target);
        if best_distance > to_child {
            let (found, mut found_distance) = search(child, target, best, best_distance);
            if child.is_leaf() {
                found_distance = to_child;
            }
            if best_distance > found_distance {
                best = found;
                best_distance = found_distance;
            }
        }
    }
    (best, best_distance)
}

/// Immutable once built, so it can be shared between threads.
#[derive(Debug, Clone)]
pub struct Tree {
    root: Option<Arc<Node>>,
}

impl Tree {
    pub fn new(entries: &[Entry]) -> Self {
        let leaves: Vec<_> = entries
            .iter()
            .map(|entry| {
                Arc::new(Node {
                    space: entry.space,
                    children: Vec::new(),
                    biome: Some(entry.biome),
                })
            })
            .collect();
        Self { root: (!leaves.is_empty()).then(|| build(leaves)) }
    }

    /// The biome nearest a quantized point: temperature, humidity, continentalness, erosion,
    /// depth, weirdness and zero.
    pub fn search(&self, target: [i64; AXES]) -> Option<&'static str> {
        self.search_after(target, &mut Last::default())
    }

    /// As `search`, starting from the box `last` found, which keeps a tie: BDS's lookup
    /// (sub_4B092D0) begins its search (sub_4AE8DA0) at the leaf it found for the point below
    /// in the same column, so a point exactly as near to another biome keeps that one. Seed
    /// 12345's lush caves and warm ocean meet so at -4992 -16 -5040, which BDS leaves ocean.
    pub fn search_after<'a>(
        &'a self,
        target: [i64; AXES],
        last: &mut Last<'a>,
    ) -> Option<&'static str> {
        let root = self.root.as_deref()?;
        let distance = last.0.map_or(i64::MAX, |node| distance(&node.space, &target));
        let found = search(root, &target, last.0, distance).0?;
        last.0 = Some(found);
        found.biome
    }
}

/// The leaf a column's previous search found.
#[derive(Default, Clone, Copy)]
pub struct Last<'a>(Option<&'a Node>);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biome::entries;

    #[test]
    fn exact_points_find_their_biome() {
        let tree = Tree::new(&entries());
        let mushroom_centre = [0, 0, -11_250, 0, 0, 0, 0];
        assert_eq!(tree.search(mushroom_centre), Some("mushroom_island"));
    }

    #[test]
    fn ice_caves_are_in_the_list() {
        assert!(entries().iter().any(|entry| entry.biome == "ice_caves"));
    }

    #[test]
    fn an_empty_tree_finds_nothing() {
        assert_eq!(Tree::new(&[]).search([0; AXES]), None);
    }
}
