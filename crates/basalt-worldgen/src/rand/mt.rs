//! MT19937, used per chunk and per feature. Generators get reseeded constantly and usually give
//! only a few numbers, so seeding and twisting happen one word at a time as draws need them.
//! Outputs are identical to an eager MT19937.

const N: usize = 624;
const M: usize = 397;
const UPPER: u32 = 0x8000_0000;
const LOWER: u32 = 0x7fff_ffff;
const MATRIX_A: u32 = 0x9908_b0df;

#[derive(Clone)]
pub struct Mt {
    state: [u32; N],
    index: usize,
    seeded: usize,
    twisted: usize,
    /// The second of a Gaussian pair, cleared on reseed.
    gauss: Option<f32>,
}

impl Mt {
    pub fn new(seed: u32) -> Self {
        let mut state = [0; N];
        state[0] = seed;
        Self { state, index: 0, seeded: 1, twisted: 0, gauss: None }
    }

    pub fn reseed(&mut self, seed: u32) {
        self.state[0] = seed;
        self.index = 0;
        self.seeded = 1;
        self.twisted = 0;
        self.gauss = None;
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.index >= self.twisted {
            if self.index >= N {
                self.twist_all();
            } else {
                self.twist_next();
            }
        }
        let mut y = self.state[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    fn twisted_word(&self, i: usize) -> u32 {
        let y = self.state[i] & UPPER | self.state[(i + 1) % N] & LOWER;
        let value = self.state[(i + M) % N] ^ (y >> 1);
        if y & 1 != 0 { value ^ MATRIX_A } else { value }
    }

    fn twist_next(&mut self) {
        let i = self.twisted;
        let needed = if i >= N - M { N - 1 } else { i + M };
        while self.seeded <= needed {
            let previous = self.state[self.seeded - 1];
            self.state[self.seeded] = 1_812_433_253u32
                .wrapping_mul(previous ^ (previous >> 30))
                .wrapping_add(self.seeded as u32);
            self.seeded += 1;
        }
        self.state[i] = self.twisted_word(i);
        self.twisted += 1;
    }

    fn twist_all(&mut self) {
        for i in 0..N {
            self.state[i] = self.twisted_word(i);
        }
        self.index = 0;
        self.twisted = N;
    }

    /// The raw output modulo `n`. The slight bias has to stay to match vanilla.
    pub fn int_n(&mut self, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        (self.next_u32() % n as u32) as i32
    }

    pub fn float(&mut self) -> f32 {
        self.double() as f32
    }

    pub fn double(&mut self) -> f64 {
        f64::from(self.next_u32()) * (1.0 / 4_294_967_296.0)
    }

    pub fn gaussian(&mut self) -> f32 {
        if let Some(value) = self.gauss.take() {
            return value;
        }
        loop {
            let x = (f64::from(2.0 * self.float()) - 1.0) as f32;
            let y = (f64::from(2.0 * self.float()) - 1.0) as f32;
            let s = x * x + y * y;
            if s < 1.0 && s != 0.0 {
                let f = (f64::from(s).ln() as f32) * -2.0;
                let scale = f64::from(f / s).sqrt() as f32;
                self.gauss = Some(y * scale);
                return x * scale;
            }
        }
    }
}

/// The per-chunk seed. It ignores the world seed, so every world has the same bedrock floor.
pub fn chunk_seed(x: i32, z: i32) -> u32 {
    341_872_712i32.wrapping_mul(x).wrapping_add(132_899_541i32.wrapping_mul(z)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_reference_mt19937() {
        // From the C++ standard: the 10000th output of mt19937 with the default seed.
        let mut mt = Mt::new(5489);
        assert_eq!(mt.next_u32(), 3_499_211_612);
        for _ in 1..9_999 {
            mt.next_u32();
        }
        assert_eq!(mt.next_u32(), 4_123_659_995);
    }

    #[test]
    fn reseeding_restarts_the_sequence() {
        let mut mt = Mt::new(7);
        let first = mt.next_u32();
        mt.gaussian();
        mt.reseed(7);
        assert_eq!(mt.next_u32(), first);
    }

    #[test]
    fn chunk_seeds_wrap() {
        assert_eq!(chunk_seed(0, 0), 0);
        assert_eq!(chunk_seed(1, 0), 341_872_712);
        assert_eq!(chunk_seed(-1, 0), 341_872_712u32.wrapping_neg());
    }
}
