//! Nether chunks hashed block by block, then biome by biome, against Helix's nether package:
//! one or more chunks of each biome and each structure kind. The chunks were found with
//! Helix's start tests for seed 12345, and the last few are spread over a second seed.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use basalt_worldgen::nether::{HEIGHT, Nether, NetherChunk};
use basalt_worldgen::overworld::feature::EntityKind;

fn nether(seed: i64) -> &'static Nether {
    static WORLDS: OnceLock<std::sync::Mutex<HashMap<i64, &'static Nether>>> = OnceLock::new();
    let worlds = WORLDS.get_or_init(Default::default);
    let mut worlds = worlds.lock().unwrap();
    worlds.entry(seed).or_insert_with(|| {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
        Box::leak(Box::new(Nether::new(seed, &data).unwrap()))
    })
}

/// FNV-1a over every block's name, then each column's biome id, as the Helix reference
/// program hashes a Nether chunk.
fn chunk_hash(nether: &Nether, chunk: &NetherChunk) -> u64 {
    let registry = nether.registry();
    let mut hash = 14_695_981_039_346_656_037u64;
    for &state in &chunk.blocks {
        let name = registry.state(state).map_or("none", |state| state.name.as_str());
        for byte in name.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211);
        }
    }
    for &biome in &chunk.biomes {
        hash = (hash ^ u64::from(biome)).wrapping_mul(1_099_511_628_211);
    }
    hash
}

fn check(seed: i64, chunks: &[((i32, i32), u64)]) -> Vec<NetherChunk> {
    let nether = nether(seed);
    let mut wrong = Vec::new();
    let mut out = Vec::new();
    for &((x, z), expected) in chunks {
        let chunk = nether.generate(x, z);
        let hash = chunk_hash(nether, &chunk);
        if hash != expected {
            wrong.push(format!("chunk {x} {z}: {hash}, Helix {expected}"));
        }
        out.push(chunk);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    out
}

fn count(chunk: &NetherChunk, name: &str) -> usize {
    let registry = nether(12345).registry();
    chunk.blocks.iter().filter(|&&b| registry.state(b).is_some_and(|s| s.name == name)).count()
}

fn entities(chunk: &NetherChunk) -> Vec<([i32; 3], EntityKind)> {
    let mut out: Vec<_> = chunk.entities.iter().map(|e| (e.position, e.kind)).collect();
    out.sort_by_key(|e| e.0);
    out
}

#[test]
fn biomes() {
    let chunks = check(
        12345,
        &[
            ((-40, -40), 8_372_606_969_393_090_548),
            ((-40, -31), 2_531_948_544_916_220_638),
            ((-40, 5), 12_653_842_370_443_098_250),
            ((-34, -40), 6_077_476_686_388_814_057),
            ((-34, 20), 13_511_174_275_909_528_023),
        ],
    );
    assert_eq!(chunks[0].blocks.len(), 16 * 16 * HEIGHT as usize);
    assert_eq!(count(&chunks[1], "minecraft:crimson_nylium"), 499);
    assert!(count(&chunks[2], "minecraft:basalt") > 0);
    assert!(count(&chunks[4], "minecraft:warped_nylium") > 0);
    // The floor and the roof are bedrock everywhere.
    let bedrock = nether(12345).registry().default_state("minecraft:bedrock").unwrap();
    for chunk in &chunks {
        assert!((0..256).all(|i| chunk.blocks[i] == bedrock));
        assert!((0..256).all(|i| chunk.blocks[127 << 8 | i] == bedrock));
    }
}

#[test]
fn fossils() {
    let chunks = check(
        12345,
        &[((-34, -37), 1_015_819_703_395_278_727), ((-34, -40), 6_077_476_686_388_814_057)],
    );
    assert_eq!(count(&chunks[0], "minecraft:bone_block"), 26);
    assert_eq!(count(&chunks[1], "minecraft:dried_ghast"), 1);
}

#[test]
fn fortress() {
    let chunks = check(
        12345,
        &[
            ((16, -18), 265_798_131_934_474_025),
            ((17, -18), 14_397_148_808_884_656_348),
            ((18, -15), 1_603_902_034_760_334_156),
        ],
    );
    let blaze = EntityKind::Spawner { mob: "minecraft:blaze" };
    assert_eq!(entities(&chunks[0]), [([267, 70, -276], blaze)]);
    let loot_table = "loot_tables/chests/nether_bridge.json";
    let chest = EntityKind::Chest { loot_table, loot_seed: 1_306_746_903 };
    assert_eq!(entities(&chunks[1]), [([277, 75, -284], chest)]);
    assert!(count(&chunks[2], "minecraft:nether_brick") > 0);
}

#[test]
fn bastions() {
    let chunks = check(
        12345,
        &[
            ((-98, -5), 9_736_141_239_536_766_377),
            ((6, -47), 2_629_949_870_383_575_838),
            ((-85, 1), 315_049_011_250_254_528),
            ((-34, 0), 17_511_993_747_030_764_760),
        ],
    );
    let loot_table = "loot_tables/chests/bastion_treasure.json";
    let chest = |loot_seed| EntityKind::Chest { loot_table, loot_seed };
    assert_eq!(
        entities(&chunks[1]),
        [
            ([101, 36, -739], chest(-426_519_304)),
            ([101, 36, -737], chest(883_792_952)),
            ([106, 39, -738], EntityKind::Plain { id: "MobSpawner" }),
        ]
    );
    for chunk in &chunks {
        assert!(count(chunk, "minecraft:polished_blackstone_bricks") > 0);
    }
}

#[test]
fn ruined_portals() {
    let chunks = check(
        12345,
        // Since template double slabs and Java's stone_slab as smooth_stone_slab (Helix worldgen
        // 4bcdeb9): the chunk 1 1 portal's blocks all match seed 12345's BDS world.
        &[((1, 1), 1_549_090_341_138_747_291), ((0, 58), 16_458_222_781_298_502_892)],
    );
    let loot_table = "loot_tables/chests/ruined_portal.json";
    let chest = EntityKind::Chest { loot_table, loot_seed: 1_426_713_629 };
    assert_eq!(entities(&chunks[0]), [([30, 85, 16], chest)]);
}

#[test]
fn second_seed() {
    check(
        -987_654_321,
        &[
            ((-348, -1765), 6_735_439_209_241_161_080),
            ((234, 2332), 8_089_193_728_239_988_723),
            ((-2605, -2407), 1_525_073_788_665_345_223),
        ],
    );
}

/// A bastion's piglins and brutes where they load on BDS 1.26.60 (seed 12345, chunk -96 -6):
/// their places in their blocks and their yaws follow the mob pieces' turns.
#[test]
fn bastion_mobs() {
    let chunk = nether(12345).generate(-96, -6);
    let mut got: Vec<_> = chunk
        .mobs
        .iter()
        .map(|m| {
            let [x, y, z] = m.pos.map(|v| (v * 100.0).round() as i64);
            (m.identifier.clone(), [x, y, z], m.rotation[0].round() as i32)
        })
        .collect();
    got.sort();
    let bds = [
        ("minecraft:piglin", [-153_037, 7_500, -8_434], -180),
        ("minecraft:piglin", [-152_940, 6_000, -9_445], 0),
        ("minecraft:piglin", [-152_934, 7_300, -8_863], 90),
        ("minecraft:piglin", [-152_640, 7_300, -9_045], 0),
        ("minecraft:piglin_brute", [-152_830, 7_300, -8_963], 42),
        ("minecraft:piglin_brute", [-152_430, 7_300, -8_963], 42),
    ];
    let bds: Vec<_> = bds.iter().map(|(id, p, yaw)| (id.to_string(), *p, *yaw)).collect();
    assert_eq!(got, bds);
}

/// Every fortress piece leaves a spawn area, clipped to the chunk, where blazes and the
/// fortress's other mobs keep spawning.
#[test]
fn fortress_pieces_leave_spawn_areas() {
    use basalt_worldgen::structure::SpawnArea;
    let areas = nether(12345).spawn_areas(16, -18);
    let spawner = [267, 70, -276];
    assert!(areas.iter().any(|(kind, b)| *kind == SpawnArea::Fortress && b.contains(spawner)), "{areas:?}");
    assert!(nether(12345).spawn_areas(0, 0).is_empty(), "no fortress there");
}
