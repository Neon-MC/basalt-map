//! Xoroshiro128++, which seeds noise and provides positional randomness.

use md5::{Digest, Md5};

const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SILVER_RATIO: u64 = 0x6A09_E667_F3BC_C909;

#[derive(Debug, Clone, Copy)]
pub struct Xoroshiro {
    lo: u64,
    hi: u64,
}

/// Expands a world seed into a 128-bit state.
pub fn seed_128(seed: i64) -> (u64, u64) {
    let lo = seed as u64 ^ SILVER_RATIO;
    (mix_13(lo), mix_13(lo.wrapping_add(GOLDEN_GAMMA)))
}

fn mix_13(z: u64) -> u64 {
    let z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Xoroshiro {
    pub fn new(lo: u64, hi: u64) -> Self {
        if lo | hi == 0 {
            return Self { lo: GOLDEN_GAMMA, hi: SILVER_RATIO };
        }
        Self { lo, hi }
    }

    /// The generator BDS gives a chunk's data-driven structure pieces (sub_CF29890), seeded as
    /// sub_D7AEA50 does: from the world seed, then from the seed mixed with the chunk by two odd
    /// draws. Each container a piece places draws its loot seed from it in turn.
    pub fn for_chunk(seed: i64, chunk_x: i32, chunk_z: i32) -> Self {
        let (lo, hi) = seed_128(seed);
        let mut random = Self::new(lo, hi);
        let a = random.next_u64() | 1;
        let b = random.next_u64() | 1;
        let mixed = a.wrapping_mul(chunk_x as u64).wrapping_add(b.wrapping_mul(chunk_z as u64));
        let (lo, hi) = seed_128((mixed ^ seed as u64) as i64);
        Self::new(lo, hi)
    }

    pub fn next_u64(&mut self) -> u64 {
        let (lo, hi) = (self.lo, self.hi);
        let out = lo.wrapping_add(hi).rotate_left(17).wrapping_add(lo);
        let hi = hi ^ lo;
        self.lo = lo.rotate_left(49) ^ hi ^ (hi << 21);
        self.hi = hi.rotate_left(28);
        out
    }

    pub fn float(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
    }

    pub fn double(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    pub fn int_n(&mut self, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        let bound = u64::from(n as u32);
        let mut product = u64::from(self.next_u64() as u32) * bound;
        if product & 0xFFFF_FFFF < bound {
            let threshold = u64::from(n.wrapping_neg() as u32 % n as u32);
            while product & 0xFFFF_FFFF < threshold {
                product = u64::from(self.next_u64() as u32) * bound;
            }
        }
        (product >> 32) as i32
    }

    pub fn fork(&mut self) -> Positional {
        let lo = self.next_u64();
        let hi = self.next_u64();
        Positional { lo, hi }
    }
}

/// Derives independent generators from a name or a block position.
#[derive(Debug, Clone, Copy)]
pub struct Positional {
    lo: u64,
    hi: u64,
}

impl Positional {
    pub fn new(lo: u64, hi: u64) -> Self {
        Self { lo, hi }
    }

    pub fn from_name(&self, name: &str) -> Xoroshiro {
        let hash = Md5::digest(name.as_bytes());
        let (first, second) = hash.split_at(8);
        let half = |bytes: &[u8]| u64::from_be_bytes(bytes.try_into().expect("half of 16 bytes"));
        Xoroshiro::new(half(first) ^ self.lo, half(second) ^ self.hi)
    }

    pub fn at(&self, x: i32, y: i32, z: i32) -> Xoroshiro {
        Xoroshiro::new(position_seed(x, y, z) as u64 ^ self.lo, self.hi)
    }

    pub fn at_wide(&self, x: i32, y: i32, z: i32) -> Xoroshiro {
        Xoroshiro::new(position_seed_wide(x, y, z) as u64 ^ self.lo, self.hi)
    }
}

/// The position hash behind per-block randomness. Its x term is multiplied in 32 bits.
pub fn position_seed(x: i32, y: i32, z: i32) -> i64 {
    position_mix(i64::from(x.wrapping_mul(3_129_871)) ^ i64::from(z).wrapping_mul(116_129_781) ^ i64::from(y))
}

/// [`position_seed`] with the x term multiplied in 64 bits, as BDS writes the hash out for the
/// frozen ocean's iceberg columns.
pub fn position_seed_wide(x: i32, y: i32, z: i32) -> i64 {
    position_mix(i64::from(x) * 3_129_871 ^ i64::from(z).wrapping_mul(116_129_781) ^ i64::from(y))
}

fn position_mix(h: i64) -> i64 {
    h.wrapping_mul(h).wrapping_mul(42_317_861).wrapping_add(h.wrapping_mul(11)) >> 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_state_is_replaced() {
        let mut zero = Xoroshiro::new(0, 0);
        assert_ne!(zero.next_u64(), 0);
    }

    #[test]
    fn matches_the_published_algorithm() {
        // First output is rotl(lo + hi, 17) + lo.
        let mut random = Xoroshiro::new(1, 2);
        assert_eq!(random.next_u64(), (3u64 << 17) + 1);
    }

    #[test]
    fn bounded_values_stay_in_range() {
        let mut random = Xoroshiro::new(1, 2);
        assert!((0..10_000).all(|_| (0..7).contains(&random.int_n(7))));
        assert_eq!(random.int_n(0), 0);
    }

    #[test]
    fn names_seed_different_streams() {
        let factory = Positional::new(1, 2);
        assert_ne!(factory.from_name("a").next_u64(), factory.from_name("b").next_u64());
    }
}
