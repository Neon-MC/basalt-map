//! `java.util.Random`, which Bedrock kept where code came from Java Edition.

const MULTIPLIER: u64 = 0x5_DEEC_E66D;
const MASK: u64 = (1 << 48) - 1;

#[derive(Debug, Clone, Copy, Default)]
pub struct Java {
    seed: u64,
}

impl Java {
    pub fn set_seed(&mut self, seed: i64) {
        self.seed = (seed as u64 ^ MULTIPLIER) & MASK;
    }

    pub fn next(&mut self, bits: u32) -> i32 {
        self.seed = self.seed.wrapping_mul(MULTIPLIER).wrapping_add(0xB) & MASK;
        (self.seed >> (48 - bits)) as i32
    }

    pub fn float(&mut self) -> f32 {
        self.next(24) as f32 / (1 << 24) as f32
    }

    pub fn int_n(&mut self, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        if n & (n - 1) == 0 {
            return ((i64::from(n) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % n;
            if bits.wrapping_sub(value).wrapping_add(n - 1) >= 0 {
                return value;
            }
        }
    }
}

fn mix(l: i64) -> i64 {
    l.wrapping_mul(l).wrapping_mul(42_317_861).wrapping_add(l.wrapping_mul(11)) >> 16
}

/// The seed for a block's structure rule. `x * 3129871` wraps at 32 bits.
pub fn block_seed(x: i32, y: i32, z: i32) -> i64 {
    let l = i64::from(x.wrapping_mul(3_129_871))
        ^ i64::from(z).wrapping_mul(116_129_781)
        ^ i64::from(y);
    mix(l)
}

/// Like [`block_seed`] with a 64-bit product, which differs once `|x| > 686`.
pub fn rule_seed(x: i32, y: i32, z: i32) -> i64 {
    let l = (i64::from(x) * 3_129_871) ^ i64::from(z).wrapping_mul(116_129_781) ^ i64::from(y);
    mix(l)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_java_util_random() {
        // new Random(42).nextInt() is -1170105035 and the next is 234785527.
        let mut random = Java::default();
        random.set_seed(42);
        assert_eq!(random.next(32), -1_170_105_035);
        assert_eq!(random.next(32), 234_785_527);
    }

    #[test]
    fn bounded_ints_match_java() {
        // Worked out from the java.util.Random specification.
        let mut random = Java::default();
        random.set_seed(42);
        assert_eq!(random.int_n(100), 30);
        assert_eq!(random.int_n(100), 63);
    }

    #[test]
    fn seeds_only_differ_where_the_product_overflows() {
        assert_eq!(block_seed(100, 64, -3), rule_seed(100, 64, -3));
        assert_ne!(block_seed(100_000, 64, -3), rule_seed(100_000, 64, -3));
    }
}
