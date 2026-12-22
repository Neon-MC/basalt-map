//! Fixed chunks of a fixed seed, hashed: every block, biome, liquid layer, block entity and mob
//! of each. A speed-up that changes any of them fails here. Run with
//! `cargo test -p basalt-worldgen --test golden -- --ignored`; `--nocapture` prints each chunk's
//! hash, to find which one moved.

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use basalt_worldgen::end::End;
use basalt_worldgen::generator::Generator;
use basalt_worldgen::nether::Nether;

const SEED: i64 = 12345;

/// FNV-1a, which no compiler update changes.
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, bytes: impl IntoIterator<Item = u8>) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn ids(&mut self, ids: &[u16]) {
        self.bytes(ids.iter().flat_map(|id| id.to_le_bytes()));
    }

    fn shown(&mut self, value: &impl Debug) {
        self.bytes(format!("{value:?}").bytes());
    }
}

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70")
}

/// Squares of chunks `side` wide, their low corners at `corners`.
fn squares(corners: &[(i32, i32)], side: i32) -> Vec<(i32, i32)> {
    let square = |&(x, z)| (0..side).flat_map(move |dx| (0..side).map(move |dz| (x + dx, z + dz)));
    corners.iter().flat_map(square).collect()
}

/// One hash over every chunk's, in order.
fn digest(dimension: &str, chunks: &[(i32, i32)], hash_of: impl Fn(i32, i32) -> u64) -> u64 {
    let mut all = Hash::new();
    for &(x, z) in chunks {
        let hash = hash_of(x, z);
        println!("{dimension} {x} {z}: {hash:016x}");
        all.bytes(hash.to_le_bytes());
    }
    all.0
}

#[test]
#[ignore = "takes a minute"]
fn overworld_chunks_are_unchanged() {
    let generator = Generator::new(SEED, &data()).unwrap();
    // Around the origin, then plains, mountains, ocean and a village far apart.
    let chunks = squares(&[(-3, -3), (40, -25), (-90, 61), (150, 150), (-13, 20)], 6);
    let digest = digest("overworld", &chunks, |x, z| {
        let chunk = generator.generate(x, z);
        let mut hash = Hash::new();
        hash.ids(&chunk.chunk.blocks);
        hash.ids(&chunk.biomes);
        hash.bytes(chunk.water.iter().map(|&water| u8::from(water)));
        hash.shown(&chunk.entities);
        hash.shown(&chunk.mobs);
        hash.0
    });
    assert_eq!(digest, 0x9033_3388_7d4d_4821, "generated Overworld chunks changed");
}

#[test]
#[ignore = "takes a minute"]
fn nether_chunks_are_unchanged() {
    let nether = Nether::new(SEED, &data()).unwrap();
    let chunks = squares(&[(-3, -3), (30, 12), (-60, -41)], 6);
    let digest = digest("nether", &chunks, |x, z| {
        let chunk = nether.generate(x, z);
        let mut hash = Hash::new();
        hash.ids(&chunk.blocks);
        hash.ids(&chunk.biomes);
        hash.shown(&chunk.entities);
        hash.shown(&chunk.mobs);
        hash.0
    });
    assert_eq!(digest, 0xb6bf_d88a_3968_d228, "generated Nether chunks changed");
}

#[test]
#[ignore = "takes a minute"]
fn end_chunks_are_unchanged() {
    let end = End::new(SEED, &data()).unwrap();
    // The main island, then outer islands with chorus and a city.
    let chunks = squares(&[(-3, -3), (-120, -66), (70, 90)], 6);
    let digest = digest("end", &chunks, |x, z| {
        let chunk = end.generate(x, z);
        let mut hash = Hash::new();
        hash.ids(&chunk.blocks);
        hash.ids(&chunk.biomes);
        hash.shown(&chunk.entities);
        hash.shown(&chunk.crystals);
        hash.shown(&chunk.mobs);
        hash.0
    });
    assert_eq!(digest, 0x47cc_b539_1f29_5bba, "generated End chunks changed");
}

/// Many more chunks, far apart and far out, for a change the fixed squares above might miss:
/// slower, so run when the generator's arithmetic changes.
#[test]
#[ignore = "takes minutes"]
fn far_chunks_are_unchanged() {
    let corners: Vec<(i32, i32)> = (0..14)
        .map(|n: i32| (n * 977 % 4001 - 2000, n * 613 % 3001 - 1500))
        .chain([(187_500, -93_750), (-1_000_000, 750_000)])
        .collect();
    let chunks = squares(&corners, 4);

    let generator = Generator::new(SEED, &data()).unwrap();
    let overworld = digest("overworld", &chunks, |x, z| {
        let chunk = generator.generate(x, z);
        let mut hash = Hash::new();
        hash.ids(&chunk.chunk.blocks);
        hash.ids(&chunk.biomes);
        hash.bytes(chunk.water.iter().map(|&water| u8::from(water)));
        hash.shown(&chunk.entities);
        hash.shown(&chunk.mobs);
        hash.0
    });
    drop(generator);
    let nether = Nether::new(SEED, &data()).unwrap();
    let nether = digest("nether", &chunks, |x, z| {
        let chunk = nether.generate(x, z);
        let mut hash = Hash::new();
        hash.ids(&chunk.blocks);
        hash.ids(&chunk.biomes);
        hash.shown(&chunk.entities);
        hash.shown(&chunk.mobs);
        hash.0
    });
    let end = End::new(SEED, &data()).unwrap();
    let end = digest("end", &chunks, |x, z| {
        let chunk = end.generate(x, z);
        let mut hash = Hash::new();
        hash.ids(&chunk.blocks);
        hash.ids(&chunk.biomes);
        hash.shown(&chunk.entities);
        hash.shown(&chunk.crystals);
        hash.shown(&chunk.mobs);
        hash.0
    });
    println!("far digests: {overworld:016x} {nether:016x} {end:016x}");
    assert_eq!(overworld, 0x906c_f009_4ad2_2483, "generated Overworld chunks changed");
    assert_eq!(nether, 0xde85_e853_01c6_e063, "generated Nether chunks changed");
    assert_eq!(end, 0xf0d3_ae8b_5f0b_2474, "generated End chunks changed");
}
