//! The block piles of village streets, written from Helix's overworld/codefeatures.go (BDS
//! 1.26.52 block pile feature, sub_4987920, block choice sub_4988060): two layers around the
//! position, each spot within a ragged radius, or else 3.1% of the time, takes the block where
//! it is air over a sturdy top face or a grass path.

use std::sync::Arc;

use super::MIN_Y;
use super::feature::{Feature, FeatureWorld};
use crate::blocks::Registry;
use crate::rand::Mt;
use crate::structure::convert::{Prop, with_prop};

#[derive(Clone, Copy)]
enum Kind {
    Plain,
    /// Hay turns on its axis.
    Hay,
    /// Packed ice, sometimes blue ice.
    Ice,
    /// Pumpkins, sometimes carved.
    Pumpkin,
}

struct Pile {
    block: u16,
    other: u16,
    kind: Kind,
}

impl Pile {
    fn pick(&self, registry: &Registry, random: &mut Mt) -> u16 {
        match self.kind {
            // BDS's sub_4BA1DC0 sets the axis state to nextInt(2): y or x.
            Kind::Hay => {
                let axis = ["y", "x"][random.int_n(2) as usize];
                with_prop(registry, self.block, "pillar_axis", Prop::Text(axis))
            }
            Kind::Ice if random.int_n(7) == 0 => self.other,
            Kind::Pumpkin if random.float() >= 0.95 => self.other,
            _ => self.block,
        }
    }

    fn try_place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, random: &mut Mt) {
        let Some(below) = w.block(x, y - 1, z) else { return };
        let path = w.registry().state(below).is_some_and(|s| s.name == "minecraft:grass_path");
        if !w.sturdy(below) && !path || w.block(x, y, z) != Some(w.blocks.air) {
            return;
        }
        let block = self.pick(w.registry(), random);
        w.set(x, y, z, block);
    }
}

impl Feature for Pile {
    fn place(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        random: &mut Mt,
    ) -> Option<[i32; 3]> {
        if y < MIN_Y + 5 {
            return None;
        }
        let a = random.int_n(2);
        let b = random.int_n(2);
        for bx in x - a - 2..x + a + 3 {
            for by in y..=y + 1 {
                for bz in z - b - 2..z + b + 3 {
                    let (dx, dz) = (x - bx, z - bz);
                    let far = random.float() * 10.0 - random.float() * 6.0;
                    if far < (dx * dx + dz * dz) as f32 && random.float() >= 0.031 {
                        continue;
                    }
                    self.try_place(w, bx, by, bz, random);
                }
            }
        }
        Some([x, y, z])
    }
}

pub fn pile_features(registry: &Registry) -> Vec<(String, Arc<dyn Feature>)> {
    let id = |name: &str| registry.default_state(&format!("minecraft:{name}"));
    let piles = [
        ("hay_pile_feature", "hay_block", "hay_block", Kind::Hay),
        ("melon_pile_feature", "melon_block", "melon_block", Kind::Plain),
        ("snow_pile_feature", "snow", "snow", Kind::Plain),
        ("ice_pile_feature", "packed_ice", "blue_ice", Kind::Ice),
        ("pumpkin_pile_feature", "pumpkin", "carved_pumpkin", Kind::Pumpkin),
    ];
    let mut out: Vec<(String, Arc<dyn Feature>)> = Vec::new();
    for (name, block, other, kind) in piles {
        if let (Some(block), Some(other)) = (id(block), id(other)) {
            out.push((format!("minecraft:{name}"), Arc::new(Pile { block, other, kind })));
        }
    }
    out
}
