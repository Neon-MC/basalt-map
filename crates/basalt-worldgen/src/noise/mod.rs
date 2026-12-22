//! Noise functions. Everything is `f32` as in vanilla, because `f64` drifts away from its terrain.

mod legacy;
mod octave;
mod perlin;
mod simplex;

pub use legacy::{Blended, GRID_XZ, GRID_Y, GridValues, LegacyOctaves, blend, limits_wanted};
pub use octave::{Normal, Octaves};
pub use perlin::{LANES, Perlin};
pub use simplex::{Simplex, SimplexOctaves};

use crate::rand::{Mt, Xoroshiro};

/// What noise draws its origin and permutation from.
pub trait Random {
    fn float(&mut self) -> f32;
    fn int_n(&mut self, n: i32) -> i32;
}

impl Random for Mt {
    fn float(&mut self) -> f32 {
        Mt::float(self)
    }

    fn int_n(&mut self, n: i32) -> i32 {
        Mt::int_n(self, n)
    }
}

impl Random for Xoroshiro {
    fn float(&mut self) -> f32 {
        Xoroshiro::float(self)
    }

    fn int_n(&mut self, n: i32) -> i32 {
        Xoroshiro::int_n(self, n)
    }
}

/// Truncates like x86, where out-of-range values become `i32::MIN`. Rust's `as` saturates
/// instead, which would change terrain at extreme coordinates.
#[inline]
pub(crate) fn truncate(value: f32) -> i32 {
    if (-2_147_483_648.0..2_147_483_648.0).contains(&value) { value as i32 } else { i32::MIN }
}

/// `f32::floor`, which the baseline x86-64 target can only call a function for: noise takes
/// three floors a sample.
#[inline(always)]
pub(crate) fn floor(value: f32) -> f32 {
    // From 2^23 up a float has no fraction.
    if !(value.abs() < 8_388_608.0) {
        return value;
    }
    let whole = value as i32 as f32;
    if whole > value {
        whole - 1.0
    } else if whole == value {
        // Itself, so that -0.0 keeps its sign.
        value
    } else {
        whole
    }
}

/// `truncate` for doubles.
#[inline]
pub(crate) fn truncate_i32(value: f64) -> i32 {
    if (-2_147_483_648.0..2_147_483_648.0).contains(&value) { value as i32 } else { i32::MIN }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_is_the_standard_floor_bit_for_bit() {
        let mut random = crate::rand::Mt::new(7);
        let check = |value: f32| {
            assert_eq!(floor(value).to_bits(), value.floor().to_bits(), "floor of {value:?}");
        };
        for value in [0.0, -0.0, 0.5, -0.5, 1.0, -1.0, 8_388_607.5, -8_388_607.5, 8_388_608.0] {
            check(value);
        }
        for value in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MIN_POSITIVE, -1.0e-40] {
            check(value);
        }
        for _ in 0..2_000_000 {
            check(f32::from_bits(random.next_u32()));
            check((random.float() - 0.5) * 70_000.0);
        }
    }

    #[test]
    fn truncation_matches_x86_when_out_of_range() {
        assert_eq!(truncate(-3.7), -3);
        assert_eq!(truncate(3.0e10), i32::MIN);
        assert_eq!(truncate(-3.0e10), i32::MIN);
        assert_eq!(truncate(f32::NAN), i32::MIN);
    }
}
