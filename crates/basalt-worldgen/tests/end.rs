//! End chunks hashed block by block, then biome by biome, against Helix's end package: the
//! main island, an outer island, the guarded pillars with their cages and crystals, end
//! gateways and an End city with its ship. The chunks were found with Helix's start tests for
//! seed 12345, and the last few are on a second seed. The ship's chest seeds and the block
//! states (stairs corners, chorus joins) follow a BDS 1.26.60 world where Helix differs.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use basalt_worldgen::end::{Crystal, End, EndChunk};
use basalt_worldgen::overworld::feature::EntityKind;

fn end(seed: i64) -> &'static End {
    static WORLDS: OnceLock<Mutex<HashMap<i64, &'static End>>> = OnceLock::new();
    let mut worlds = WORLDS.get_or_init(Default::default).lock().unwrap();
    worlds.entry(seed).or_insert_with(|| {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
        Box::leak(Box::new(End::new(seed, &data).unwrap()))
    })
}

const FNV: u64 = 14_695_981_039_346_656_037;

fn mix(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |h, &b| (h ^ u64::from(b)).wrapping_mul(1_099_511_628_211))
}

/// FNV-1a over every block's name, then each column's biome id, as the Helix reference
/// program hashes an End chunk.
fn chunk_hash(end: &End, chunk: &EndChunk) -> u64 {
    let registry = end.registry();
    let mut hash = FNV;
    for &state in &chunk.blocks {
        hash = mix(hash, registry.state(state).map_or("none", |s| s.name.as_str()).as_bytes());
    }
    for &biome in &chunk.biomes {
        hash = (hash ^ u64::from(biome)).wrapping_mul(1_099_511_628_211);
    }
    hash
}

fn check(seed: i64, chunks: &[((i32, i32), u64)]) -> Vec<EndChunk> {
    let end = end(seed);
    let mut wrong = Vec::new();
    let mut out = Vec::new();
    for &((x, z), expected) in chunks {
        let chunk = end.generate(x, z);
        let hash = chunk_hash(end, &chunk);
        if hash != expected {
            wrong.push(format!("chunk {x} {z}: {hash}, Helix {expected}"));
        }
        out.push(chunk);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    out
}

fn count(chunk: &EndChunk, name: &str) -> usize {
    let registry = end(12345).registry();
    chunk.blocks.iter().filter(|&&b| registry.state(b).is_some_and(|s| s.name == name)).count()
}

fn entities(chunk: &EndChunk) -> Vec<([i32; 3], EntityKind)> {
    let mut out: Vec<_> = chunk.entities.iter().map(|e| (e.position, e.kind)).collect();
    out.sort_by_key(|e| e.0);
    out
}

#[test]
fn islands() {
    let chunks =
        check(12345, &[((0, 0), 4_999_455_445_504_775_145), ((65, 5), 1_156_040_446_190_267_890)]);
    assert_eq!(count(&chunks[0], "minecraft:end_stone"), 14_084);
    assert_eq!(count(&chunks[1], "minecraft:chorus_plant"), 26);
}

#[test]
fn pillars() {
    let chunks = check(
        12345,
        &[((-3, 0), 3_146_910_203_035_065_876), ((-1, -3), 11_940_825_991_775_519_329)],
    );
    assert_eq!(count(&chunks[0], "minecraft:iron_bars"), 42);
    assert_eq!(chunks[0].crystals, [Crystal { block: [-42, 83, 0] }]);
    assert_eq!(chunks[1].crystals, [Crystal { block: [-12, 80, -39] }]);
}

#[test]
fn gateways() {
    let chunks = check(
        12345,
        &[((103, -1), 5_555_021_114_347_323_764), ((117, 26), 10_664_084_299_326_692_112)],
    );
    let gateway = EntityKind::EndGateway { exit: [100, 50, 0] };
    assert_eq!(entities(&chunks[0]), [([1648, 69, -2], gateway)]);
    // Helix has a gateway at (1881, 70, 416); BDS's origin 117 25 grows its chorus around
    // origin 117 24's, which takes the draws the gateway would have passed with.
    assert!(entities(&chunks[1]).is_empty());
}

#[test]
fn city_and_ship() {
    let chunks = check(
        12345,
        &[
            ((-112, -58), 10_534_667_328_786_759_969),
            ((-111, -58), 6_117_510_184_927_535_547),
            ((-113, -58), 16_517_746_202_089_180_615),
            ((-116, -58), 14_547_513_598_404_227_393),
        ],
    );
    let loot_table = "loot_tables/chests/end_city_treasure.json";
    assert_eq!(
        entities(&chunks[0]),
        [
            ([-1779, 93, -917], EntityKind::Chest { loot_table, loot_seed: 943_335_197 }),
            ([-1779, 93, -915], EntityKind::Chest { loot_table, loot_seed: 1_786_683_148 }),
            ([-1779, 94, -916], EntityKind::ItemFrame { item: "minecraft:elytra" }),
        ]
    );
    assert_eq!(entities(&chunks[1]), [([-1772, 97, -916], EntityKind::Skull { skull_type: 5 })]);
    let healing = Some((22, "minecraft:strong_healing"));
    let brewing = EntityKind::BrewingStand { potions: [healing, None, healing] };
    assert_eq!(entities(&chunks[2]), [([-1797, 96, -916], brewing)]);
    let banners = entities(&chunks[3]);
    assert_eq!(banners.len(), 9);
    let patterns: &[(i32, &str)] = &[(0, "tt"), (0, "bt")];
    assert!(
        banners.iter().all(|(_, kind)| *kind == EntityKind::PatternBanner { base: 13, patterns })
    );
    // The Sentry markers' shulkers, where BDS 1.26.60 spawns them.
    let shulkers: Vec<_> = chunks[..3].iter().flat_map(|c| &c.mobs).map(|m| m.pos).collect();
    let expected = [[-1779.5, 93.0, -915.5], [-1798.5, 100.0, -917.5], [-1798.5, 95.0, -913.5]];
    assert_eq!(shulkers, expected);
}

#[test]
fn exit_portal() {
    let end = end(12345);
    let registry = end.registry();
    for (open, expected) in
        [(false, 11_574_921_452_212_461_254), (true, 15_570_994_444_317_453_180)]
    {
        let blocks = end.exit_portal(open);
        assert_eq!(blocks.len(), 153);
        assert_eq!(blocks[0].pos[1], 65);
        let mut hash = FNV;
        for b in &blocks {
            let name = &registry.state(b.id).unwrap().name;
            hash = mix(hash, format!("{} {} {} {name};", b.pos[0], b.pos[1], b.pos[2]).as_bytes());
        }
        assert_eq!(hash, expected, "open {open}");
    }
}

#[test]
fn second_seed() {
    check(
        -987_654_321,
        &[
            ((-1, -3), 13_412_480_148_615_234_793),
            ((2, 1), 5_554_283_078_009_285_878),
            ((150, -90), 7_953_624_082_515_474_469),
            ((-120, 77), 6_196_452_245_567_815_955),
        ],
    );
}
