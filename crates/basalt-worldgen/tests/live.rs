//! Features placed into a running world, as a sapling's tree is: the blocks they set and the
//! block entities they make both come back for the server to place.

use std::path::Path;

use basalt_worldgen::generator::Generator;
use basalt_worldgen::overworld::feature::{EntityKind, LiveWorld};

/// Sand up to y 63 and air above.
struct Desert {
    sand: u16,
    air: u16,
}

impl LiveWorld for Desert {
    fn block(&mut self, _x: i32, y: i32, _z: i32) -> Option<u16> {
        Some(if y <= 63 { self.sand } else { self.air })
    }

    fn biome(&mut self, _x: i32, _y: i32, _z: i32) -> Option<u16> {
        Some(0)
    }

    fn height(&mut self, _x: i32, _z: i32) -> i32 {
        64
    }
}

#[test]
fn a_live_feature_hands_back_its_block_entities() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let registry = generator.registry();
    let sand = registry.default_state("minecraft:sand").unwrap();
    let mut world = Desert { sand, air: generator.air() };
    let (grew, placed, entities) =
        generator.grow_feature("minecraft:desert_well_feature", [8, 70, 8], 7, &mut world);
    assert!(grew);
    let suspicious = registry.default_state("minecraft:suspicious_sand").unwrap();
    let spots: Vec<_> = placed.iter().filter(|(_, b)| *b == suspicious).map(|(p, _)| *p).collect();
    assert_eq!(spots.len(), 2);
    assert_eq!(entities.len(), 2);
    for e in &entities {
        assert!(spots.contains(&e.position));
        assert!(matches!(e.kind, EntityKind::Brushable { .. }));
    }
}
