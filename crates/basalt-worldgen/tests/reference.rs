//! Values produced by Helix's original Go code. Noise compares raw bits, since any rounding
//! difference here would change every world. The terrain and feature values come from Helix with
//! every structure kind, since jigsaw structures adjust the terrain fill around their pieces.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use basalt_worldgen::biome::{Block, Surface, Tree, entries, load_defs};
use basalt_worldgen::generator::Generator;
use basalt_worldgen::noise::{
    Blended, GRID_XZ, GRID_Y, GridValues, LegacyOctaves, Normal, Octaves, Perlin, Simplex,
    SimplexOctaves,
};
use basalt_worldgen::overworld::aquifer::Aquifer;
use basalt_worldgen::overworld::climate::{BiomeSource, Column};
use basalt_worldgen::overworld::density::{DensityNoises, Grids, interpolate, squeeze};
use basalt_worldgen::overworld::fill::{Chunk, Fill, FillBlocks, Vein, bedrock_floor};
use basalt_worldgen::overworld::terrain::Shape;
use basalt_worldgen::overworld::{HEIGHT, WorldNoises};
use basalt_worldgen::rand::{
    Java, Mt, Xoroshiro, block_seed, chunk_seed, position_seed, rule_seed, seed_128,
};
use serde_json::Value;

#[test]
fn java_random() {
    let mut random = Java::default();
    random.set_seed(42);
    assert_eq!(random.int_n(100), 30);
    assert_eq!(random.int_n(100), 63);
    assert_eq!(random.int_n(1024), 699);
    assert_eq!(random.int_n(7), 3);
    assert_eq!(random.float().to_bits(), 1_050_546_296);
}

#[test]
fn position_hashes() {
    assert_eq!(block_seed(1234, -5, 987_654), 113_797_162_918_483);
    assert_eq!(rule_seed(1234, -5, 987_654), -99_335_402_429_869);
    assert_eq!(position_seed(-77, 64, 3000), -39_940_566_684_638);
    assert_eq!(chunk_seed(-1234, 5678), 2_020_185_398);
}

#[test]
fn mersenne_twister() {
    let mut mt = Mt::new(123_456);
    assert_eq!(mt.next_u32(), 545_331_265);
    assert_eq!(mt.int_n(1000), 594);
    assert_eq!(mt.float().to_bits(), 1_064_794_834);
    assert_eq!(mt.double().to_bits(), 4_606_264_814_172_372_992);
    assert_eq!(mt.gaussian().to_bits(), 3_213_073_685);
    assert_eq!(mt.gaussian().to_bits(), 1_063_399_458);
}

#[test]
fn xoroshiro_and_noise() {
    let (lo, hi) = seed_128(-987_654_321);
    assert_eq!((lo, hi), (1_764_412_863_008_151_955, 1_672_175_165_007_966_110));

    let mut random = Xoroshiro::new(lo, hi);
    assert_eq!(random.next_u64(), 9_633_629_151_803_832_565);
    assert_eq!(random.int_n(256), 135);
    assert_eq!(random.int_n(1_000_000_007), 349_008_408);
    assert_eq!(random.float().to_bits(), 1_039_866_576);
    assert_eq!(random.double().to_bits(), 4_606_839_066_684_944_587);

    let factory = random.fork();
    let mut named = factory.from_name("minecraft:temperature");
    assert_eq!(named.next_u64(), 17_487_359_885_838_869_664);
    assert_eq!(factory.at(10, -20, 30).next_u64(), 2_605_640_014_119_423_284);

    let perlin = Perlin::new(&mut named);
    let octaves = Octaves::new(factory, -7, &[1.0, 0.0, 1.0, 0.5, 2.0]);
    let mut ridge = factory.from_name("minecraft:ridge");
    let normal = Normal::new(&mut ridge, -8, &[0.0, 1.0, 1.5, 0.0, 1.0, 0.0]);

    let expected: [[u32; 3]; 4] = [
        [3_172_533_504, 1_042_450_206, 3_197_604_826],
        [3_175_190_553, 3_184_077_546, 1_045_450_647],
        [3_192_772_530, 3_169_704_294, 1_041_812_598],
        [1_056_697_856, 3_164_259_496, 1_051_831_887],
    ];
    for (i, row) in expected.iter().enumerate() {
        let v = i as f32 * 13.37 - 20.5;
        assert_eq!(perlin.sample(v, v * 0.5, -v).to_bits(), row[0], "perlin {i}");
        assert_eq!(octaves.sample(v * 10.0, -v, v * 3.0).to_bits(), row[1], "octaves {i}");
        assert_eq!(normal.sample(-v, v * 2.0, v * 7.0).to_bits(), row[2], "normal {i}");
    }
}

/// Folds values into one number, so a whole grid can be compared at once.
fn fingerprint(values: &[f32]) -> u64 {
    values.iter().fold(14_695_981_039_346_656_037, |hash: u64, value| {
        (hash ^ u64::from(value.to_bits())).wrapping_mul(1_099_511_628_211)
    })
}

#[test]
fn every_noise_type() {
    let (lo, hi) = seed_128(12345);
    let factory = Xoroshiro::new(lo, hi).fork();

    let mut random = factory.from_name("minecraft:terrain");
    let blended = Blended::new(&mut random);
    let expected = [
        ([0.0, 0.0, 0.0], 12_815_978_417_555_674_530, 3_246_436_917, 1_110_697_610),
        ([-40.0, -8.0, 96.0], 15_593_929_668_568_299_483, 3_244_002_756, 1_109_288_760),
        ([3_000_000.0, 0.0, -3_000_000.0], 4_675_543_560_553_740_536, 1_103_379_638, 1_095_119_446),
    ];
    for (start, hash, first, last) in expected {
        let mut grid: GridValues = [0.0; GRID_XZ * GRID_Y * GRID_XZ];
        blended.grid(&mut grid, start);
        assert_eq!(fingerprint(&grid), hash, "blended {start:?}");
        assert_eq!(grid[0].to_bits(), first);
        assert_eq!(grid[grid.len() - 1].to_bits(), last);
    }

    let mut mt = Mt::new(777);
    let legacy = LegacyOctaves::new(&mut mt, 8);
    let mut cells = vec![0.0; 3 * 3 * 33];
    legacy.add_grid(&mut cells, 3, 33, [2.0, 0.0, -5.0], 684.412, 342.206);
    assert_eq!(legacy.scale().to_bits(), 998_277_249);
    assert_eq!(fingerprint(&cells), 13_372_852_442_145_693_038);
    assert_eq!(legacy.sample(12.5, 40.25, -7.75).to_bits(), 3_247_216_111);

    let mut random = factory.from_name("minecraft:simplex");
    let octaves = SimplexOctaves::new(&mut random, 4, true);
    let other = SimplexOctaves::new(&mut mt, 3, false);
    let single = Simplex::new(&mut mt);
    let mut depth = [0.0; 256];
    octaves.surface_depth(&mut depth, -32, 48);
    assert_eq!(octaves.scale.to_bits(), 1_032_358_025);
    assert_eq!(fingerprint(&depth), 2_496_213_203_968_131_744);
    assert_eq!(octaves.sum_2(1.5, -2.5).to_bits(), 1_079_617_154);
    assert_eq!(octaves.sum_3(0.0, 3.25, -9.0).to_bits(), 3_221_459_840);

    other.surface_noise(&mut depth, 16, -16, 0.0625);
    assert_eq!(fingerprint(&depth), 11_359_636_031_753_072_209);
    assert_eq!(other.sum_2(-100.0, 0.0).to_bits(), 1_061_129_682);
    assert_eq!(single.sample_2(0.0, 0.0).to_bits(), 0);
    assert_eq!(single.sample_3(-1.0, 0.0, 1.0).to_bits(), 3_028_596_189);

    let normal = Normal::from_mt(&mut mt, -4, &[1.0, 0.0, 2.0, 1.0]);
    assert_eq!(normal.sample(3.5, 6.5, -2.0).to_bits(), 3_191_446_350);
    assert_eq!(normal.sample(1e7, -1e7, 3e9).to_bits(), 1_042_633_495);

    let far = Perlin::new(&mut random);
    assert_eq!(far.sample(5e9, -5e9, 7e8).to_bits(), 0);
}

fn hash_text(hash: u64, text: &str) -> u64 {
    text.bytes().fold(hash, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211))
}

/// Compares every climate box, then 200,000 searches. Ties decide where biome borders fall.
fn check_biomes(count: usize, names: usize, boxes: u64, searches: u64) {
    const FNV: u64 = 14_695_981_039_346_656_037;
    let list = entries();
    let mut seen = HashSet::new();
    let mut hash = FNV;
    for entry in &list {
        seen.insert(entry.biome);
        hash = hash_text(hash, entry.biome);
        for param in entry.space {
            hash = (hash ^ param.min as u64).wrapping_mul(1_099_511_628_211);
            hash = (hash ^ param.max as u64).wrapping_mul(1_099_511_628_211);
        }
    }
    assert_eq!((list.len(), seen.len()), (count, names));
    assert_eq!(hash, boxes);

    let tree = Tree::new(&list);
    let mut state = 88_172_645_463_325_252u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % 26_001) as i64 - 13_000
    };
    let mut hash = FNV;
    for _ in 0..200_000 {
        let target = [next(), next(), next(), next(), next(), next(), 0];
        hash = hash_text(hash, tree.search(target).unwrap());
    }
    assert_eq!(hash, searches);
}

#[test]
fn biome_selection() {
    check_biomes(7595, 57, 6_934_846_752_064_100_026, 9_331_485_698_384_566_228);
}

fn block_text(block: &Block) -> String {
    let mut text = block.name.clone();
    for (key, value) in &block.states {
        let value = match value {
            Value::String(value) => value.clone(),
            Value::Number(value) => value.as_f64().unwrap().to_string(),
            other => other.to_string(),
        };
        text += &format!(",{key}={value}");
    }
    text
}

fn blocks_text(blocks: &[Block]) -> String {
    blocks.iter().map(block_text).collect::<Vec<_>>().join(";")
}

fn surface_text(surface: Option<&Surface>) -> String {
    let Some(s) = surface else { return "none".to_string() };
    let mut out = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        s.kind,
        block_text(&s.top),
        block_text(&s.mid),
        block_text(&s.sea_floor),
        block_text(&s.foundation),
        block_text(&s.sea),
        s.sea_floor_depth,
        s.max_puddle_depth,
        block_text(&s.clay_material),
        block_text(&s.hard_clay_material),
        s.bryce_pillars,
        s.has_forest,
        s.noise_name,
        s.first_octave,
    );
    for amplitude in &s.amplitudes {
        out += &format!("|{}", amplitude.to_bits());
    }
    out += &format!(
        "|{}|{}|{}|{}",
        blocks_text(&s.non_replaceable),
        blocks_text(&s.floor_materials),
        blocks_text(&s.ceiling_materials),
        block_text(&s.beach_material),
    );
    for specifier in &s.specifiers {
        let (min, max) = (specifier.min.to_bits(), specifier.max.to_bits());
        out += &format!("|{min},{max},{}", block_text(&specifier.block));
    }
    out
}

#[test]
fn biome_definitions() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70/vanilla/biomes");
    let defs = load_defs(&dir).unwrap();
    let mut names: Vec<_> = defs.keys().collect();
    names.sort();
    assert_eq!(names.len(), 90);

    let mut hash = 14_695_981_039_346_656_037;
    for name in names {
        let d = &defs[name];
        let mut line = format!(
            "{}|{}|{}|{}|{}|{}|{}",
            d.name,
            d.temperature.to_bits(),
            surface_text(d.surface.as_ref()),
            surface_text(d.subsurface.as_ref()),
            d.partially_frozen,
            d.village,
            d.tags.join(","),
        );
        for a in &d.adjustments {
            line += &format!(
                "|{},{},{},{},{},{},{},{},{},{}",
                a.frequency_scale.to_bits(),
                a.min.to_bits(),
                a.max.to_bits(),
                a.height_min,
                a.height_max,
                block_text(&a.top),
                block_text(&a.mid),
                block_text(&a.sea_floor),
                block_text(&a.foundation),
                block_text(&a.sea),
            );
        }
        if let Some(s) = &d.steep {
            let material = block_text(&s.material);
            line += &format!("|{material},{},{},{},{}", s.north, s.south, s.west, s.east);
        }
        hash = hash_text(hash, &line);
    }
    assert_eq!(hash, 6_550_141_712_224_989_271);
}

fn mix(hash: &mut u64, value: u64) {
    *hash = (*hash ^ value).wrapping_mul(1_099_511_628_211);
}

fn check_terrain(
    noises: &WorldNoises,
    deps: (&Shape, &Tree, &HashMap<&'static str, u16>),
    seed: i64,
    chunk: (i32, i32),
    expected: [u64; 3],
) {
    const FNV: u64 = 14_695_981_039_346_656_037;
    let (shape, tree, ids) = deps;
    let (cx, cz) = chunk;

    let mut columns = [Column::default(); 25];
    let mut column_hash = FNV;
    for i in 0..5 {
        for k in 0..5 {
            let column = noises.climate.column(shape, cx * 4 + i, cz * 4 + k);
            columns[(i * 5 + k) as usize] = column;
            for value in [column.offset, column.factor, column.jag, column.erosion] {
                mix(&mut column_hash, u64::from(value.to_bits()));
            }
            for value in column.climate {
                mix(&mut column_hash, value as u64);
            }
        }
    }

    let source = BiomeSource { climate: &noises.climate, shape, tree, ids, seed };
    let mut biomes = vec![0u16; 16 * 16 * HEIGHT];
    source.fill(cx, cz, &mut biomes);
    let mut biome_hash = FNV;
    biomes.iter().for_each(|&biome| mix(&mut biome_hash, u64::from(biome)));

    let mut grids =
        Grids { density: Box::new([0.0; 5 * 41 * 5]), aux: Box::new([[0.0; 5 * 41 * 5]; 7]) };
    let density =
        DensityNoises { blended: &noises.blended, caves: &noises.caves, ores: &noises.ores };
    density.fill(cx, cz, &columns, &mut grids);
    let mut density_hash = FNV;
    for value in grids.density.iter().chain(grids.aux.iter().flatten()) {
        mix(&mut density_hash, u64::from(value.to_bits()));
    }
    for dy in [0, 3, 6] {
        let value = squeeze(interpolate(&grids.density, [1, 10, 2], [3, dy, 1]));
        mix(&mut density_hash, u64::from(value.to_bits()));
    }

    assert_eq!([column_hash, biome_hash, density_hash], expected, "seed {seed} chunk {chunk:?}");
}

#[test]
fn terrain_columns_biomes_and_density() {
    let list = entries();
    let mut ids: HashMap<&'static str, u16> = HashMap::new();
    for entry in &list {
        let next = ids.len() as u16;
        ids.entry(entry.biome).or_insert(next);
    }
    let tree = Tree::new(&list);
    let shape = Shape::default();
    let deps = (&shape, &tree, &ids);

    let noises = WorldNoises::new(12345);
    let chunks: [((i32, i32), [u64; 3]); 4] = [
        ((0, 0), [9441378435512208768, 10932577580655653026, 10465916466325090357]),
        ((-3, 7), [9796445230835825181, 2646177064052189697, 17955410135802144860]),
        ((120, -48), [6739040781758701041, 15069871619279421093, 5923874183202314346]),
        ((-60000, 60000), [6706425278379580999, 9519240463759287077, 10902284214521286173]),
    ];
    for (chunk, expected) in chunks {
        check_terrain(&noises, deps, 12345, chunk, expected);
    }

    let noises = WorldNoises::new(-987654321);
    let chunks: [((i32, i32), [u64; 3]); 4] = [
        ((0, 0), [17165265146239838117, 5131533825278485285, 6705027598901935913]),
        ((-3, 7), [6763612901377828937, 6424066672532190235, 582856317594217605]),
        ((120, -48), [4283551889227704210, 4597825995997148370, 4564333354874011111]),
        ((-60000, 60000), [17346982624021642033, 995348184096678693, 14521904428449606679]),
    ];
    for (chunk, expected) in chunks {
        check_terrain(&noises, deps, -987654321, chunk, expected);
    }
}

fn check_blocks(
    noises: &WorldNoises,
    shape: &Shape,
    chunk: (i32, i32),
    hash: u64,
    counts: [usize; 12],
) {
    let (cx, cz) = chunk;
    let blocks = FillBlocks {
        air: 0,
        stone: 1,
        deepslate: 2,
        water: 3,
        lava: 4,
        bedrock: 5,
        veins: [
            Vein { ore: 6, raw: 7, filler: 8, min_y: 0, max_y: 50 },
            Vein { ore: 9, raw: 10, filler: 11, min_y: -60, max_y: -8 },
        ],
    };

    let mut columns = [Column::default(); 25];
    for i in 0..5 {
        for k in 0..5 {
            columns[(i * 5 + k) as usize] = noises.climate.column(shape, cx * 4 + i, cz * 4 + k);
        }
    }
    let mut grids =
        Grids { density: Box::new([0.0; 5 * 41 * 5]), aux: Box::new([[0.0; 5 * 41 * 5]; 7]) };
    let density =
        DensityNoises { blended: &noises.blended, caves: &noises.caves, ores: &noises.ores };
    density.fill(cx, cz, &columns, &mut grids);

    let mut aquifer = Aquifer::new(&noises.aquifers, &noises.climate, shape, cx, cz);
    let fill = Fill {
        blocks: &blocks,
        deep: &noises.deep,
        ore: &noises.ores.positional,
        gap: &noises.ores.gap,
        adjust: None,
    };
    let mut output = Chunk::default();
    fill.run(cx, cz, &grids, &mut aquifer, &mut output);
    bedrock_floor(&mut Mt::new(chunk_seed(cx, cz)), blocks.bedrock, &mut output);

    let mut found = [0; 12];
    let mut fingerprint = 14_695_981_039_346_656_037;
    for &block in &output.blocks {
        mix(&mut fingerprint, u64::from(block));
        found[usize::from(block)] += 1;
    }
    assert_eq!(found, counts, "chunk {chunk:?}");
    assert_eq!(fingerprint, hash, "chunk {chunk:?}");
}

#[test]
fn block_fill_with_aquifers_and_veins() {
    let shape = Shape::default();

    let noises = WorldNoises::new(12345);
    check_blocks(
        &noises,
        &shape,
        (0, 0),
        16166078310985048733,
        [65890, 9452, 15872, 6102, 0, 899, 0, 0, 0, 14, 0, 75],
    );
    check_blocks(
        &noises,
        &shape,
        (-3, 7),
        10813137886223460000,
        [66374, 13423, 16023, 1582, 0, 902, 0, 0, 0, 0, 0, 0],
    );
    check_blocks(
        &noises,
        &shape,
        (120, -48),
        17262158555702214161,
        [66376, 12742, 16081, 2180, 27, 898, 0, 0, 0, 0, 0, 0],
    );
    check_blocks(
        &noises,
        &shape,
        (-60000, 60000),
        14210995675399871253,
        [66239, 14499, 16687, 0, 0, 879, 0, 0, 0, 0, 0, 0],
    );

    let noises = WorldNoises::new(-987654321);
    check_blocks(
        &noises,
        &shape,
        (0, 0),
        17626269264242419865,
        [65792, 12857, 16656, 2100, 0, 899, 0, 0, 0, 0, 0, 0],
    );
    check_blocks(
        &noises,
        &shape,
        (-3, 7),
        12903599690333197773,
        [66717, 11203, 15136, 3757, 0, 902, 0, 0, 0, 106, 1, 482],
    );
    check_blocks(
        &noises,
        &shape,
        (120, -48),
        300468866183627142,
        [65748, 14995, 16663, 0, 0, 898, 0, 0, 0, 0, 0, 0],
    );
    check_blocks(
        &noises,
        &shape,
        (-60000, 60000),
        15455237203642129687,
        [72260, 8503, 16662, 0, 0, 879, 0, 0, 0, 0, 0, 0],
    );
}

/// Generates a grid of chunks through `Generator`, comparing block names at every position.
fn check_surfaces(seed: i64, expected: u64, sampled: &[(&str, usize)]) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let mut ids: HashMap<&'static str, u16> = HashMap::new();
    for entry in &entries() {
        let next = ids.len() as u16;
        ids.entry(entry.biome).or_insert(next);
    }
    let generator = Generator::with_ids(seed, &data, ids).unwrap();
    let registry = generator.registry();

    let mut hash = 14_695_981_039_346_656_037;
    let mut counts: HashMap<String, usize> = HashMap::new();
    for x in 0..8 {
        for z in 0..8 {
            let generated = generator.generate_surface((x - 4) * 96, (z - 4) * 96);
            for &block in &generated.chunk.blocks {
                let name = registry.state(block).map_or("none", |state| state.name.as_str());
                hash = hash_text(hash, name);
                match counts.get_mut(name) {
                    Some(count) => *count += 1,
                    None => {
                        counts.insert(name.to_string(), 1);
                    }
                }
            }
        }
    }
    for (name, count) in sampled {
        assert_eq!(counts.get(*name).copied().unwrap_or(0), *count, "{name}");
    }
    assert_eq!(hash, expected);
}

#[test]
fn surfaces_on_a_wide_grid_of_chunks() {
    check_surfaces(
        12345,
        4_929_945_817_730_466_964,
        &[
            ("minecraft:air", 4_199_178),
            ("minecraft:grass_block", 7_137),
            ("minecraft:hardened_clay", 827),
            ("minecraft:red_terracotta", 894),
            ("minecraft:sulfur", 7_436),
            ("minecraft:cinnabar", 10_058),
            ("minecraft:snow", 237),
            ("minecraft:sandstone", 9_233),
        ],
    );
    check_surfaces(
        -987_654_321,
        12_987_708_647_567_466_166,
        &[
            ("minecraft:air", 4_142_988),
            ("minecraft:podzol", 9),
            ("minecraft:hardened_clay", 4_393),
            ("minecraft:orange_terracotta", 2_067),
            ("minecraft:sandstone", 18_449),
        ],
    );
}

/// Finds chunks for targeted checks. Run with `--ignored --nocapture` to list them.
#[test]
#[ignore = "only needed to pick chunks"]
fn find_rare_surfaces() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let registry = generator.registry();
    let wanted = ["minecraft:packed_ice", "minecraft:ice", "minecraft:red_sand", "minecraft:mud"];
    let swamp = 6u16;
    let mut found: HashMap<&str, Vec<(i32, i32)>> = HashMap::new();
    for x in -40..40 {
        for z in -40..40 {
            let (cx, cz) = (x * 37, z * 37);
            let generated = generator.generate_surface(cx, cz);
            for &name in &wanted {
                let list = found.entry(name).or_default();
                let present = list.len() < 3
                    && generated.chunk.blocks.iter().any(|&block| {
                        registry.state(block).is_some_and(|state| state.name == name)
                    });
                if present {
                    list.push((cx, cz));
                }
            }
            let list = found.entry("swampland").or_default();
            let top = (64 + 64) << 8;
            if list.len() < 3 && generated.biomes[top..top + 256].contains(&swamp) {
                list.push((cx, cz));
            }
        }
    }
    println!("{found:?}");
}

/// Chunks picked for the surfaces the wide grid never reaches: icebergs, ice, red sand and swamps.
/// The icebergs are as BDS 1.26.70.3 makes them, checked with tools/bds-compare.
#[test]
fn rare_surfaces() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let mut ids: HashMap<&'static str, u16> = HashMap::new();
    for entry in &entries() {
        let next = ids.len() as u16;
        ids.entry(entry.biome).or_insert(next);
    }
    let generator = Generator::with_ids(12345, &data, ids).unwrap();
    let registry = generator.registry();

    let chunks = [
        (-1147, 370),
        (-1110, 851),
        (-1443, -962),
        (-1406, -1480),
        (-1221, -518),
        (-1110, -1036),
        (-1480, 629),
        (-1443, 666),
        (-1295, 370),
        (-1258, 37),
    ];
    let mut hash = 14_695_981_039_346_656_037;
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (x, z) in chunks {
        for &block in &generator.generate_surface(x, z).chunk.blocks {
            let name = registry.state(block).map_or("none", |state| state.name.as_str());
            hash = hash_text(hash, name);
            *counts.entry(name).or_default() += 1;
        }
    }

    let expected = [
        ("minecraft:air", 615_541),
        ("minecraft:ice", 85),
        ("minecraft:packed_ice", 15_570),
        ("minecraft:powder_snow", 301),
        ("minecraft:snow", 523),
        ("minecraft:mud", 1_068),
        ("minecraft:red_sand", 158),
        ("minecraft:orange_terracotta", 1_954),
        ("minecraft:water", 9_180),
    ];
    for (name, count) in expected {
        assert_eq!(counts.get(name).copied().unwrap_or(0), count, "{name}");
    }
    assert_eq!(hash, 13_988_511_171_156_674_084);
}

/// A spaced grid, then a block of neighbouring chunks, since tunnels cross chunk borders.
fn check_carving(seed: i64, expected: u64, sampled: [(&str, usize); 8]) {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let mut ids: HashMap<&'static str, u16> = HashMap::new();
    for entry in &entries() {
        let next = ids.len() as u16;
        ids.entry(entry.biome).or_insert(next);
    }
    let generator = Generator::with_ids(seed, &data, ids).unwrap();
    let registry = generator.registry();

    let grid = (0..8).flat_map(|x| (0..8).map(move |z| ((x - 4) * 96, (z - 4) * 96)));
    let block = (-3..3).flat_map(|x| (-3..3).map(move |z| (x, z)));
    let mut hash = 14_695_981_039_346_656_037;
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (x, z) in grid.chain(block) {
        for &state in &generator.generate_carved(x, z).chunk.blocks {
            let name = registry.state(state).map_or("none", |state| state.name.as_str());
            hash = hash_text(hash, name);
            *counts.entry(name).or_default() += 1;
        }
    }
    for (name, count) in sampled {
        assert_eq!(counts.get(name).copied().unwrap_or(0), count, "{name}");
    }
    assert_eq!(hash, expected);
}

#[test]
fn caves_and_canyons() {
    check_carving(
        12345,
        5_957_175_963_728_482_231,
        [
            ("minecraft:air", 6_639_145),
            ("minecraft:stone", 1_164_346),
            ("minecraft:water", 329_807),
            ("minecraft:lava", 4_137),
            ("minecraft:deepslate", 1_485_510),
            ("minecraft:sand", 4_070),
            ("minecraft:sandstone", 9_210),
            ("minecraft:dirt", 29_184),
        ],
    );
    check_carving(
        -987_654_321,
        5_936_117_579_790_933_885,
        [
            ("minecraft:air", 6_674_161),
            ("minecraft:stone", 1_193_237),
            ("minecraft:water", 329_376),
            ("minecraft:lava", 2_907),
            ("minecraft:deepslate", 1_450_442),
            ("minecraft:sand", 14_735),
            ("minecraft:sandstone", 18_214),
            ("minecraft:dirt", 26_321),
        ],
    );
}

/// Ore and stone blob counts in two full chunks, as BDS 1.26.70.3 generated them (seed 12345,
/// read with tools/bds-compare). They differ from 1.26.60's: its rules run in another order.
#[test]
fn ores() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let registry = generator.registry();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (x, z) in [(-36, -3), (-35, -2)] {
        for &state in &generator.generate(x, z).chunk.blocks {
            let name = registry.state(state).map_or("none", |state| state.name.as_str());
            *counts.entry(name).or_default() += 1;
        }
    }
    let bds = [
        ("andesite", 2267),
        ("coal_ore", 182),
        ("copper_ore", 150),
        ("deepslate_copper_ore", 18),
        ("deepslate_diamond_ore", 39),
        ("deepslate_gold_ore", 23),
        ("deepslate_iron_ore", 51),
        ("deepslate_lapis_ore", 13),
        ("deepslate_redstone_ore", 60),
        ("diorite", 2886),
        ("dirt", 632),
        ("gold_ore", 6),
        ("granite", 3720),
        ("gravel", 1167),
        ("iron_ore", 104),
        ("lapis_ore", 8),
        ("redstone_ore", 2),
        ("tuff", 3270),
    ];
    for (name, count) in bds {
        let found = counts.get(format!("minecraft:{name}").as_str()).copied().unwrap_or(0);
        assert_eq!(found, count, "{name}");
    }
}

/// Whole chunks BDS 1.26.70.3 generated, hashed by block name as `--hash` in tools/bds-compare
/// hashes BDS's world: features, structures and the freeze included.
#[test]
fn bds_chunks() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let chunks: [(i64, &[(i32, i32, u64)]); 2] = [
        (
            12345,
            &[
                (-3, 0, 3_549_006_919_573_961_588),
                (-3, 1, 14_841_624_733_268_696_405),
                (-2, 2, 10_266_314_698_869_579_889),
                (-1, 1, 6_471_055_052_492_527_088),
                (1, 1, 12_725_629_883_307_098_322),
                (2, 1, 5_479_048_228_357_002_978),
            ],
        ),
        (
            -987_654_321,
            &[
                (-3, 1, 5_593_541_118_170_266_336),
                (-3, 2, 3_908_382_336_280_826_449),
                (-2, 1, 13_652_009_611_045_704_363),
                (-1, 1, 9_421_846_821_999_248_158),
                (0, -2, 2_207_738_763_417_132_040),
                (0, -1, 14_797_587_648_590_761_494),
                (0, 0, 17_993_515_067_874_152_948),
                (0, 1, 1_044_976_283_550_191_194),
                (0, 2, 12_175_428_986_786_078_883),
                (1, -2, 11_147_869_823_830_339_992),
                (1, -1, 4_966_707_637_423_917_764),
                (1, 0, 15_574_828_053_528_538_031),
                (1, 1, 18_130_252_496_446_034_223),
                (2, -1, 16_812_880_036_685_281_724),
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (seed, expected) in chunks {
        let generator = Generator::new(seed, &data).unwrap();
        let registry = generator.registry();
        for &(x, z, bds) in expected {
            let mut hash = 14_695_981_039_346_656_037;
            for &state in &generator.generate(x, z).chunk.blocks {
                hash = hash_text(hash, registry.state(state).map_or("none", |s| s.name.as_str()));
            }
            if hash != bds {
                wrong.push(format!("seed {seed} chunk {x} {z}: {hash}, BDS {bds}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Counts of a seed 12345 world's cave blocks in four chunks, beside what BDS 1.26.70.3 made there.
#[test]
fn sulfur_and_ice_caves() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
    let generator = Generator::new(12345, &data).unwrap();
    let registry = generator.registry();
    let count = |chunks: [(i32, i32); 4]| {
        let mut count: HashMap<&str, usize> = HashMap::new();
        for (x, z) in chunks {
            for &state in &generator.generate(x, z).chunk.blocks {
                let name = registry.state(state).map_or("none", |s| s.name.as_str());
                *count.entry(name.strip_prefix("minecraft:").unwrap_or(name)).or_default() += 1;
            }
        }
        move |name: &str| count.get(name).copied().unwrap_or(0)
    };
    // BDS: 85 pool water, 1 potent sulfur, 342 spikes.
    let sulfur = count([(74, 46), (74, 47), (75, 46), (75, 47)]);
    assert_eq!(sulfur("potent_sulfur"), 1);
    assert!((80..=90).contains(&sulfur("water")), "{} pool water", sulfur("water"));
    assert!(sulfur("sulfur_spike") > 150, "{} spikes", sulfur("sulfur_spike"));
    // BDS: no icicle without the experiment, 23,026 packed ice with its large icicles.
    let ice = count([(56, 12), (56, 13), (57, 12), (57, 13)]);
    assert_eq!(ice("icicle"), 0);
    assert!(ice("packed_ice").abs_diff(23_026) < 40, "{} packed ice", ice("packed_ice"));
}
