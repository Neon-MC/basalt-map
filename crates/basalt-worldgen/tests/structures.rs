//! Chunks holding each structure kind. Each is checked by a hash of the blocks its structures set
//! before features run, recorded from Basalt, and by its block entities, loot seeds and mobs.
//! The chunks were found with Helix's start tests for the two seeds.

use std::path::Path;

use basalt_worldgen::generator::{Generated, Generator};
use basalt_worldgen::overworld::feature::EntityKind;

fn generator(seed: i64) -> Generator {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    Generator::new(seed, &data).unwrap()
}

/// FNV-1a over the index and name of every block the chunk's structures set.
fn structure_hash(generator: &Generator, x: i32, z: i32) -> u64 {
    let registry = generator.registry();
    let mut hash = 14_695_981_039_346_656_037u64;
    for (index, state) in generator.structure_blocks(x, z) {
        let name = registry.state(state).map_or("none", |state| state.name.as_str());
        for byte in (index as u32).to_le_bytes().into_iter().chain(name.bytes()) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211);
        }
    }
    hash
}

fn check(seed: i64, chunks: &[((i32, i32), u64)]) -> Vec<Generated> {
    let generator = generator(seed);
    let mut wrong = Vec::new();
    let mut out = Vec::new();
    for &((x, z), expected) in chunks {
        let hash = structure_hash(&generator, x, z);
        if hash != expected {
            wrong.push(format!("chunk {x} {z}: {hash}, expected {expected}"));
        }
        out.push(generator.generate(x, z));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    out
}

fn loot(generated: &Generated) -> Vec<([i32; 3], &'static str, i32)> {
    let mut out: Vec<_> = generated
        .entities
        .iter()
        .filter_map(|entity| match entity.kind {
            EntityKind::Chest { loot_table, loot_seed }
            | EntityKind::Brushable { loot_table, loot_seed }
            | EntityKind::Dispenser { loot_table, loot_seed } => {
                Some((entity.position, loot_table, loot_seed))
            }
            _ => None,
        })
        .collect();
    out.sort();
    out
}

#[test]
fn desert_pyramid() {
    let chunks = check(
        12345,
        &[((-141, 41), 14_569_606_751_555_181_622), ((-140, 42), 6_427_541_949_487_704_214)],
    );
    let table = "loot_tables/chests/desert_pyramid.json";
    let sand = "loot_tables/entities/desert_pyramid_brushable_block.json";
    assert_eq!(
        loot(&chunks[0]),
        [
            ([-2248, 52, 666], table, 1_251_793_500),
            ([-2246, 52, 664], table, 1_568_373_090),
            ([-2246, 52, 668], table, 1_446_854_941),
            ([-2244, 52, 666], table, 572_516_541),
            ([-2241, 60, 669], sand, 77_544_260),
            ([-2241, 60, 671], sand, -1_047_039_066),
            ([-2241, 62, 670], sand, 1_667_170_584),
        ]
    );
}

#[test]
fn jungle_temple() {
    let chunks = check(12345, &[((-82, 43), 13_740_333_742_103_300_866)]);
    let (chest, trap) =
        ("loot_tables/chests/jungle_temple.json", "loot_tables/chests/dispenser_trap.json");
    assert_eq!(
        loot(&chunks[0]),
        [
            ([-1309, 108, 689], trap, 1_098_175_034),
            ([-1304, 107, 691], chest, 1_034_252_448),
            ([-1303, 107, 698], chest, 699_299_550),
            ([-1303, 108, 691], trap, 900_832_548),
        ]
    );
}

#[test]
fn witch_hut() {
    let chunks = check(-987_654_321, &[((-115, 43), 14_668_053_781_200_025_273)]);
    let kinds: Vec<_> = chunks[0].entities.iter().map(|e| (e.position, e.kind)).collect();
    assert!(kinds.contains(&(
        [-1839, 67, 693],
        EntityKind::FlowerPot { plant: Some("minecraft:red_mushroom") }
    )));
    assert!(
        kinds.iter().any(|&(p, k)| p == [-1836, 66, 694]
            && matches!(k, EntityKind::Cauldron { potion: Some(_) }))
    );
}

#[test]
fn igloos() {
    // An igloo's top, turned into the chunk west of its start, and another's basement.
    let chunks = check(
        12345,
        &[
            ((33, 40), 18_006_216_248_432_094_488),
            ((65, 143), 2_132_373_536_133_859_255),
            ((64, 143), 13_094_273_417_030_075_460),
        ],
    );
    let ids = |generated: &Generated| {
        let mut ids: Vec<_> = generated.entities.iter().filter_map(|e| e.kind.id()).collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&chunks[0]), ["Bed", "Bed", "Furnace"]);
    assert_eq!(
        ids(&chunks[1]),
        ["Bed", "Bed", "BrewingStand", "Cauldron", "Chest", "FlowerPot", "Furnace", "Sign"]
    );
    assert_eq!(
        loot(&chunks[1]),
        [([1044, 38, 2303], "loot_tables/chests/igloo_chest.json", 1_241_330_935)]
    );
    // BDS's igloo still places the old villager and zombie villager.
    let placed: Vec<_> = (chunks[2].mobs.iter())
        .filter(|m| m.identifier != CART)
        .map(|m| (m.identifier.as_str(), m.pos))
        .collect();
    let villager = ("minecraft:villager", [1039.0, 38.0, 2302.0]);
    assert_eq!(placed, [villager, ("minecraft:zombie_villager", [1039.0, 38.0, 2300.0])]);
}

#[test]
fn ocean_ruins() {
    let chunks = check(
        12345,
        &[((-15, 2), 18_384_320_652_545_781_773), ((-138, 146), 13_152_803_348_266_577_138)],
    );
    let small = "loot_tables/chests/underwater_ruin_small.json";
    let chests = |g| loot(g).into_iter().filter(|e| e.1 == small).collect::<Vec<_>>();
    // A trial chamber's dispensers lie under the first ruin, whose chest BDS's world of seed
    // 12345 has.
    let first: Vec<_> = chests(&chunks[0]).into_iter().filter(|e| e.0[1] > 0).collect();
    assert_eq!(first, [([-239, 33, 37], small, 501_053_516)]);
    assert_eq!(chests(&chunks[1]), [([-2204, 36, 2348], small, 1_510_350_383)]);
}

/// Where getGeneratedStructures finds seed 12345's ocean ruins: each start's box, as BDS's
/// (scratchpad sa/or2) holds the ruin at chunk -15 2 at y 32..55, the one at chunk -138 146 at
/// 37..46, where a mineshaft reaches up to 41, and the big ruin and its cluster at chunk -120 141
/// from -1940 45 2247 to -1904 71 2274.
#[test]
fn ocean_ruin_start_boxes() {
    let generator = generator(12345);
    let ruins = |x, y, z| generator.structures_at(x, y, z).contains(&"minecraft:ruins");
    let ranges = |x, z| (20..80).filter(|&y| ruins(x, y, z)).collect::<Vec<_>>();
    assert_eq!(ranges(-237, 35), (32..=55).collect::<Vec<_>>());
    assert!(ruins(-240, 40, 32) && ruins(-234, 40, 39) && !ruins(-241, 40, 35) && !ruins(-237, 40, 40));
    assert_eq!(ranges(-2205, 2348), (37..=46).collect::<Vec<_>>());
    assert_eq!(generator.structures_at(-2205, 40, 2348).first(), Some(&"minecraft:mineshaft"));
    // Asking after one structure alone answers as the full list does.
    for (at, name) in [([-2205, 40, 2348], "minecraft:mineshaft"), ([-2205, 40, 2348], "minecraft:ruins")] {
        assert!(generator.in_structure(at[0], at[1], at[2], name));
    }
    assert!(!generator.in_structure(-237, 40, 35, "minecraft:mineshaft"));
    assert!(!generator.in_structure(-2205, 47, 2348, "minecraft:ruins"));
    assert_eq!(ranges(-1912, 2264), (45..=71).collect::<Vec<_>>());
    assert!(ruins(-1940, 50, 2247) && ruins(-1904, 50, 2274) && !ruins(-1941, 50, 2260) && !ruins(-1920, 50, 2275));
}

/// The archaeology processor's suspicious gravel and loot seeds, as BDS's world of seed 12345
/// has them in a ruin8 crossing chunks 1 26 and 1 27.
#[test]
fn ocean_ruin_archaeology() {
    let generator = generator(12345);
    let table = "loot_tables/entities/cold_ocean_ruins_brushable_block.json";
    let mut got = loot(&generator.generate(1, 26));
    got.sort();
    assert_eq!(
        got,
        [
            ([18, 42, 431], table, -1_644_732_157),
            ([19, 42, 430], table, 1_853_877_092),
            ([19, 42, 431], table, 1_132_431_929),
            ([20, 42, 430], table, 560_185_602),
            ([20, 42, 431], table, -86_672_234),
            ([21, 42, 431], table, 1_853_877_092),
        ]
    );
}

#[test]
fn shipwrecks() {
    let chunks = check(
        12345,
        &[
            ((-14, -6), 14_210_645_482_018_490_516),
            ((-14, -7), 11_358_144_127_894_248_920),
            ((-5, 32), 2_340_104_481_002_059_593),
        ],
    );
    assert_eq!(
        loot(&chunks[1]),
        [
            ([-215, 52, -100], "loot_tables/chests/shipwreck.json", 1_323_318_085),
            ([-212, 51, -105], "loot_tables/chests/shipwrecktreasure.json", 1_980_832_149),
        ]
    );
    assert_eq!(
        loot(&chunks[2]),
        [([-75, 56, 520], "loot_tables/chests/shipwrecksupply.json", 1_457_962_141)]
    );
}

#[test]
fn buried_treasure() {
    let chunks = check(12345, &[((-36, -3), 2_469_645_051_868_555_862)]);
    assert_eq!(
        loot(&chunks[0]),
        [([-568, 81, -40], "loot_tables/chests/buriedtreasure.json", 318_253_109)]
    );
}

#[test]
fn ruined_portals() {
    let chunks = check(
        12345,
        &[((7, 6), 15_295_577_325_187_913_932), ((24, -23), 3_257_898_601_154_387_320)],
    );
    let portal = "loot_tables/chests/ruined_portal.json";
    assert_eq!(loot(&chunks[1]), [([388, 131, -366], portal, 829_676_848)]);
}

#[test]
fn fossils() {
    // Fossils are features, so they're counted in the finished chunk; BDS has the first's 72.
    let generator = generator(12345);
    let bones = |x, z| count(&generator, &generator.generate(x, z), "minecraft:bone_block");
    assert_eq!([bones(-138, 40), bones(-147, 36)], [72, 81]);
    // Seed 7's fossil by an ocean ruin, half under the sea: BDS 1.26.60 has 52 bone blocks there,
    // the first at -1270 15 -1467 (scratchpad mx2/fo).
    let seven = self::generator(7);
    assert_eq!(count(&seven, &seven.generate(-80, -92), "minecraft:bone_block"), 52);
}

/// The record of a mineshaft's chest minecart spot, which isn't a mob.
const CART: &str = "minecraft:chest_minecart";

fn mobs(generated: &Generated) -> Vec<(String, String)> {
    let mut out: Vec<_> = (generated.mobs.iter())
        .filter(|m| m.identifier != CART)
        .map(|m| (m.identifier.clone(), m.event.clone()))
        .collect();
    out.sort();
    out
}

fn count(generator: &Generator, generated: &Generated, name: &str) -> usize {
    let registry = generator.registry();
    generated
        .chunk
        .blocks
        .iter()
        .filter(|&&b| registry.state(b).is_some_and(|s| s.name == name))
        .count()
}

#[test]
fn villages() {
    let chunks = check(
        12345,
        &[
            ((-59, 13), 18_153_158_404_916_429_706),
            ((54, -49), 15_675_352_815_573_832_079),
            ((6, 90), 8_083_908_180_298_709_922),
        ],
    );
    let golem = ("minecraft:iron_golem".to_string(), "minecraft:from_village".to_string());
    let cat = ("minecraft:cat".to_string(), "minecraft:spawn_from_village".to_string());
    let villager =
        ("minecraft:villager_v2".to_string(), "minecraft:spawn_from_village".to_string());
    assert_eq!(mobs(&chunks[0]), [cat.clone(), cat.clone(), cat.clone(), golem, villager]);
    assert_eq!(mobs(&chunks[1]), [cat]);
    let bells: Vec<_> = chunks[0]
        .entities
        .iter()
        .filter(|e| e.kind.id() == Some("Bell"))
        .map(|e| e.position)
        .collect();
    assert_eq!(bells, [[-941, 99, 213]]);
}

#[test]
fn pillager_outpost() {
    let chunks = check(
        12345,
        &[
            ((34, 8), 12_440_939_270_523_005_635),
            ((34, 7), 15_185_166_930_664_189_895),
            ((35, 8), 14_695_981_039_346_656_037),
        ],
    );
    let banners: Vec<_> = chunks[0]
        .entities
        .iter()
        .filter(|e| e.kind.id() == Some("Banner"))
        .map(|e| e.position)
        .collect();
    assert_eq!(banners, [[548, 158, 128], [554, 158, 128]]);
    let table = "loot_tables/chests/pillager_outpost.json";
    assert_eq!(loot(&chunks[1]), [([554, 159, 119], table, 2_110_958_942)]);
    let pillager = ("minecraft:pillager".to_string(), "minecraft:entity_spawned".to_string());
    let captain =
        ("minecraft:pillager".to_string(), "minecraft:spawn_as_illager_captain".to_string());
    let mut expected = vec![pillager; 7];
    expected.push(captain);
    assert_eq!(mobs(&chunks[1]), expected);
    assert_eq!(mobs(&chunks[2]), []);
}

#[test]
fn ancient_city() {
    let generator = generator(12345);
    assert_eq!(structure_hash(&generator, -19, -13), 2_290_371_679_468_987_702);
    let chunk = generator.generate(-19, -13);
    assert!(count(&generator, &chunk, "minecraft:deepslate_bricks") > 0);
}

#[test]
fn trail_ruins() {
    let chunks = check(12345, &[((-99, 3), 5_282_755_868_074_753_322)]);
    // Where BDS's suspicious gravel is in this chunk, with its loot tables.
    let found: Vec<_> = loot(&chunks[0]).into_iter().map(|(at, table, _)| (at, table)).collect();
    assert_eq!(found.len(), 30);
    let common = "loot_tables/entities/trail_ruins_brushable_block_common.json";
    assert!(found.contains(&([-1582, 55, 56], common)));
    let rare = "loot_tables/entities/trail_ruins_brushable_block_rare.json";
    assert!(found.contains(&([-1580, 55, 54], rare)));
    // BDS's seeds there, the same in every world of the seed.
    let seeds = loot(&chunks[0]);
    assert!(seeds.contains(&([-1582, 55, 56], common, 1_433_258_221)));
    assert!(seeds.contains(&([-1580, 55, 54], rare, 32_716_229)));
}

#[test]
fn trial_chambers() {
    let chunks = check(12345, &[((-15, 3), 14_107_957_371_186_097_672)]);
    let vaults: Vec<_> = chunks[0]
        .entities
        .iter()
        .filter(|e| e.kind.id() == Some("Vault"))
        .map(|e| e.position)
        .collect();
    assert_eq!(vaults, [[-233, -26, 53]]);
}

#[test]
fn abandoned_camp() {
    let chunks = check(12345, &[((61, 25), 9_234_420_079_839_128_671)]);
    let camp = "loot_tables/chests/abandoned_camp_common_chest.json";
    // The seed is the chunk's structure generator's draw, as BDS's camp chests at -5885 66
    // -1188 and -5883 66 -1178 have theirs.
    assert_eq!(loot(&chunks[0]), [([979, 70, 412], camp, -1_997_462_640)]);
}

fn spawners(generated: &Generated) -> Vec<([i32; 3], &'static str)> {
    let mut out: Vec<_> = generated
        .entities
        .iter()
        .filter_map(|entity| match entity.kind {
            EntityKind::Spawner { mob } => Some((entity.position, mob)),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

#[test]
fn mineshafts() {
    let chunks = check(
        12345,
        &[
            ((-13, 9), 7_593_186_010_842_102_340),
            ((-303, -303), 1_990_086_929_734_954_055),
            ((-305, -303), 4_056_475_041_379_713_487),
        ],
    );
    // One spawner a spider corridor: the one crossing into this chunk from x -212 has its
    // spawner in chunk -14 9, which builds first.
    let spider = "minecraft:cave_spider";
    assert_eq!(spawners(&chunks[0]), [([-195, 9, 159], spider)]);
    // Badlands mineshafts are built of dark oak.
    assert!(count(&generator(12345), &chunks[1], "minecraft:dark_oak_planks") > 0);
    // BDS's world of seed 12345 has none here either.
    assert!(spawners(&chunks[2]).is_empty());
    // A chest minecart spot of each corridor section the chunk's box reaches: a simulated player
    // near BDS's world brought one cart, at the block (-194, 6, 190).
    let carts: Vec<_> = (generator(12345).generate(-13, 11).mobs.iter())
        .filter(|m| m.identifier == CART)
        .map(|m| m.pos)
        .collect();
    assert_eq!(carts.len(), 16);
    assert!(carts.contains(&[-194.0, 6.0, 190.0]));
}

#[test]
fn stronghold() {
    let chunks = check(
        12345,
        &[
            ((92, -50), 10_043_346_735_925_506_621),
            ((90, -53), 14_952_448_135_619_442_157),
            ((91, -52), 9_331_499_256_821_612_310),
        ],
    );
    let generator = generator(12345);
    assert_eq!(count(&generator, &chunks[0], "minecraft:end_portal_frame"), 9);
    assert_eq!(spawners(&chunks[0]), [([1473, 36, -798], "minecraft:silverfish")]);
    // BDS's world of seed 12345 has this crossing's chest.
    let crossing = "loot_tables/chests/stronghold_crossing.json";
    let chests: Vec<_> = loot(&chunks[1]).into_iter().filter(|&(_, t, _)| t == crossing).collect();
    assert_eq!(chests, [([1444, 19, -833], crossing, 1_585_632_588)]);
}

/// The monument at 4696 4904, which BDS 1.26.70.3 still locates. The one these checks used to
/// stand on, at 312 1784, is gone: ice caves lie under it now. The elder guardians stand as BDS
/// 1.26.60 placed them in that one, turned with this monument.
#[test]
fn ocean_monument() {
    let chunks = check(
        12345,
        &[
            ((293, 305), 985_017_455_214_602_215),
            ((293, 306), 14_912_855_682_791_550_989),
            ((292, 305), 12_276_589_153_572_801_042),
        ],
    );
    let generator = generator(12345);
    assert_eq!(count(&generator, &chunks[1], "minecraft:sea_lantern"), 36);
    let mut elders: Vec<[f64; 3]> = (290..=296)
        .flat_map(|x| (303..=309).map(move |z| (x, z)))
        .flat_map(|(x, z)| generator.generate(x, z).mobs)
        .filter(|m| m.identifier != CART)
        .inspect(|m| assert_eq!(m.identifier, "minecraft:elder_guardian"))
        .map(|m| m.pos)
        .collect();
    elders.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(elders, [[4699.5, 53.0, 4903.5], [4717.5, 41.0, 4882.5], [4717.5, 41.0, 4925.5]]);
}

#[test]
fn woodland_mansion() {
    let chunks = check(
        12345,
        &[
            ((-541, 348), 3_177_564_216_625_301_876),
            ((-540, 350), 18_400_620_008_980_873_709),
            ((646, 587), 271_157_063_113_446_664),
        ],
    );
    let mansion = "loot_tables/chests/woodland_mansion.json";
    assert_eq!(loot(&chunks[0]), [([-8647, 82, 5579], mansion, 1_861_069_031)]);
    let spawned = |id: &str| (format!("minecraft:{id}"), "minecraft:entity_spawned".to_string());
    let (vindicator, evoker) = (spawned("vindicator"), spawned("evocation_illager"));
    assert_eq!(mobs(&chunks[1]), [evoker, vindicator.clone(), vindicator]);
    assert_eq!(loot(&chunks[2]), [([10350, 80, 9393], mansion, 1_533_350_267)]);
}

/// Where BDS's `/locate structure stronghold` points from each column of seed 12345, the
/// same search an eye of ender flies by.
#[test]
fn ender_eye_targets() {
    let g = generator(12345);
    let bds = [
        ((0, 0), (1458, -830)),
        ((5000, 5000), (7570, 4402)),
        ((-12000, 3000), (-11614, 4802)),
        ((40000, -25000), (39522, -27134)),
        ((1000, -800), (1458, -830)),
    ];
    for ((x, z), (bx, bz)) in bds {
        assert_eq!(g.ender_eye_target(x, z), Some([bx, 32, bz]), "from {x} {z}");
    }
}

/// Where BDS 1.26.70.3's `/locate structure` points from four columns of seed 12345, by the
/// overworld's structure names each feature takes. They are 1.26.60's but for the monument
/// nearest 0 0: the one at 312 1784 has ice caves under it now, which are no monument biome.
#[test]
fn locate_points_where_bds_does() {
    let g = generator(12345);
    let names = |feature: &str| -> Vec<String> {
        match feature {
            "temple" => ["desert_pyramid", "jungle_pyramid", "swamp_hut", "igloo"].map(|n| format!("minecraft:{n}")).to_vec(),
            "buriedtreasure" => vec!["minecraft:buried_treasure".to_string()],
            other => vec![format!("minecraft:{other}")],
        }
    };
    let bds = [
        ((0, 0), "stronghold", (1458, -830)),
        ((0, 0), "mineshaft", (-224, 176)),
        ((0, 0), "temple", (552, 648)),
        ((0, 0), "monument", (1848, -1400)),
        ((0, 0), "mansion", (-8584, 5592)),
        ((0, 0), "pillager_outpost", (552, 136)),
        ((0, 0), "ruins", (-168, -152)),
        ((0, 0), "shipwreck", (-216, -88)),
        ((0, 0), "buriedtreasure", (-184, 264)),
        ((0, 0), "ruined_portal", (120, 104)),
        ((0, 0), "ancient_city", (-312, -216)),
        ((0, 0), "trial_chambers", (9, 233)),
        ((0, 0), "village", (-488, 248)),
        ((5000, 5000), "village", (5160, 5240)),
        ((5000, 5000), "stronghold", (7570, 4402)),
        ((5000, 5000), "mineshaft", (5008, 5024)),
        ((5000, 5000), "temple", (3096, 3352)),
        ((5000, 5000), "monument", (4696, 4904)),
        ((5000, 5000), "mansion", (10328, 9352)),
        ((5000, 5000), "pillager_outpost", (2936, 2760)),
        ((5000, 5000), "ruins", (4824, 4872)),
        ((5000, 5000), "shipwreck", (4840, 4712)),
        ((5000, 5000), "buriedtreasure", (5064, 5080)),
        ((5000, 5000), "ruined_portal", (4616, 4568)),
        ((5000, 5000), "ancient_city", (5176, 5576)),
        ((5000, 5000), "trial_chambers", (5081, 5047)),
        ((5000, 5000), "trail_ruins", (5186, 6322)),
        ((-12000, 3000), "village", (-12744, 2936)),
        ((-12000, 3000), "stronghold", (-11614, 4802)),
        ((-12000, 3000), "mineshaft", (-11936, 3056)),
        ((-12000, 3000), "temple", (-13528, 3368)),
        ((-12000, 3000), "monument", (-11560, 280)),
        ((-12000, 3000), "mansion", (-8584, 5592)),
        ((-12000, 3000), "pillager_outpost", (-12488, 3208)),
        ((-12000, 3000), "ruins", (-11368, 3288)),
        ((-12000, 3000), "shipwreck", (-11304, 3176)),
        ((-12000, 3000), "buriedtreasure", (-12280, 3272)),
        ((-12000, 3000), "ruined_portal", (-11944, 2840)),
        ((-12000, 3000), "ancient_city", (-12504, 4664)),
        ((-12000, 3000), "trial_chambers", (-12361, 3049)),
        ((-12000, 3000), "trail_ruins", (-12979, 2733)),
        ((1000, -800), "village", (872, -776)),
        ((1000, -800), "stronghold", (1458, -830)),
        ((1000, -800), "mineshaft", (960, -672)),
        ((1000, -800), "temple", (1336, -1224)),
        ((1000, -800), "monument", (1848, -1400)),
        ((1000, -800), "mansion", (-8584, 5592)),
        ((1000, -800), "pillager_outpost", (552, 136)),
        ((1000, -800), "ruins", (1656, -1416)),
        ((1000, -800), "shipwreck", (664, -1752)),
        ((1000, -800), "buriedtreasure", (1416, -1400)),
        ((1000, -800), "ruined_portal", (872, -952)),
        ((1000, -800), "ancient_city", (152, -1432)),
        ((1000, -800), "trail_ruins", (1458, -1442)),
    ];
    for ((x, z), feature, (bx, bz)) in bds {
        let wanted = names(feature);
        let found = g.locate_structure(&|name| wanted.iter().any(|w| w == name), x, z, 100);
        assert_eq!(found.map(|p| (p[0], p[2])), Some((bx, bz)), "{feature} from {x} {z}");
    }
}

/// Every brittle ice block BDS 1.26.70.3 placed in chunk 456 -40 of seed 236621124415672384: the
/// lids of its ice crevasses (Helix's TestCrevasseMatchesBDS).
const BRITTLE_ICE: [[i32; 3]; 64] = [
    [7307, 0, -635], [7307, 0, -634], [7308, 0, -634], [7308, 0, -633], [7308, 0, -632], [7309, 0, -630],
    [7309, 0, -629], [7310, 0, -629], [7310, 0, -628], [7302, 1, -640], [7303, 1, -640], [7304, 1, -640],
    [7303, 1, -639], [7304, 1, -639], [7305, 1, -639], [7303, 1, -638], [7304, 1, -638], [7305, 1, -638],
    [7303, 1, -637], [7304, 1, -637], [7305, 1, -637], [7306, 1, -637], [7303, 1, -636], [7304, 1, -636],
    [7305, 1, -636], [7306, 1, -636], [7303, 1, -635], [7304, 1, -635], [7305, 1, -635], [7306, 1, -635],
    [7304, 1, -634], [7305, 1, -634], [7306, 1, -634], [7305, 1, -633], [7306, 1, -633], [7307, 1, -633],
    [7306, 1, -632], [7307, 1, -632], [7306, 1, -631], [7307, 1, -631], [7308, 1, -631], [7306, 1, -630],
    [7307, 1, -630], [7308, 1, -630], [7308, 1, -629], [7309, 1, -628], [7300, 1, -626], [7300, 1, -625],
    [7301, 1, -625], [7302, 1, -625], [7298, 2, -626], [7299, 2, -626], [7297, 2, -625], [7298, 2, -625],
    [7299, 2, -625], [7296, 3, -628], [7297, 3, -628], [7296, 3, -627], [7297, 3, -627], [7298, 3, -627],
    [7296, 3, -626], [7297, 3, -626], [7296, 3, -625], [7296, 4, -629],
];

#[test]
fn ice_crevasses_lay_brittle_ice_where_bds_did() {
    let generator = generator(236621124415672384);
    let registry = generator.registry().clone();
    let brittle = registry.default_state("minecraft:brittle_ice").unwrap();
    let generated = generator.generate(456, -40);
    let mut found: Vec<[i32; 3]> = (generated.chunk.blocks.iter().enumerate())
        .filter(|&(_, &block)| block == brittle)
        .map(|(i, _)| [456 * 16 + (i & 15) as i32, (i >> 8) as i32 - 64, -40 * 16 + (i >> 4 & 15) as i32])
        .collect();
    let mut wanted = BRITTLE_ICE.to_vec();
    found.sort_unstable();
    wanted.sort_unstable();
    assert_eq!(found, wanted);
}

/// Each chunk's structure spawn areas, where natural spawning keeps spawning their mobs: the
/// outpost's watchtower, the swamp hut and every monument piece, each clipped to the chunk.
#[test]
fn structures_leave_spawn_areas() {
    use basalt_worldgen::structure::SpawnArea;
    let g = generator(12345);
    let in_chunk = |[x, _, z]: [i32; 3], kind: SpawnArea| {
        let areas = g.spawn_areas(x >> 4, z >> 4);
        assert!(areas.iter().all(|(_, b)| b.min[0] >> 4 == x >> 4 && b.max[2] >> 4 == z >> 4), "clipped");
        areas.iter().any(|&(k, _)| k == kind)
    };
    assert!(in_chunk([552, 0, 136], SpawnArea::Outpost), "the outpost's watchtower");
    assert!(in_chunk([1848, 0, -1400], SpawnArea::Monument), "the monument");
    let hut = g.locate_structure(&|name| name == "minecraft:swamp_hut", 0, 0, 100).expect("a swamp hut");
    assert!(in_chunk(hut, SpawnArea::SwampHut), "the swamp hut at {hut:?}");
    assert!(!in_chunk([1000, 0, -800], SpawnArea::SwampHut), "no hut where there is none");
}
