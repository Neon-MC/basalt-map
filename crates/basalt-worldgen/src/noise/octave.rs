//! Layered Perlin noise, which every climate and terrain noise is built from.

use super::Perlin;
use super::perlin::{LANES, Lanes};
use crate::rand::{Mt, Positional, Xoroshiro};

/// Offsets the second set of a [`Normal`] so the two don't line up.
const SECOND_INPUT_FACTOR: f32 = 1.018_126_8;

#[derive(Debug, Clone)]
pub struct Octaves {
    octaves: Vec<Option<Perlin>>,
    amplitudes: Vec<f32>,
    first_input: f32,
    first_value: f32,
}

impl Octaves {
    /// Octave `i` is seeded from the name `octave_<first + i>`. Zero amplitude skips it entirely.
    pub fn new(factory: Positional, first: i32, amplitudes: &[f32]) -> Self {
        let octaves = amplitudes
            .iter()
            .zip(first..)
            .map(|(&amplitude, index)| {
                (amplitude != 0.0)
                    .then(|| Perlin::new(&mut factory.from_name(&format!("octave_{index}"))))
            })
            .collect();
        let count = amplitudes.len() as i32;
        Self {
            octaves,
            amplitudes: amplitudes.to_vec(),
            first_input: power_of_two(first),
            first_value: power_of_two(count - 1) / (power_of_two(count) - 1.0),
        }
    }

    /// Builds from a Mersenne Twister. Octave `-first` is drawn first, then the rest going down,
    /// with unused ones skipping the 262 draws they would have taken.
    fn from_mt(random: &mut Mt, first: i32, amplitudes: &[f32]) -> Self {
        let count = amplitudes.len();
        let mut octaves = vec![None; count];
        let start = -first;
        let first_octave = Perlin::from_mt(random);
        for level in (0..start).rev() {
            match amplitudes.get(level as usize) {
                Some(&amplitude) if amplitude != 0.0 => {
                    octaves[level as usize] = Some(Perlin::from_mt(random));
                }
                _ => {
                    for _ in 0..262 {
                        random.next_u32();
                    }
                }
            }
        }
        if let Some(&amplitude) = usize::try_from(start).ok().and_then(|i| amplitudes.get(i))
            && amplitude != 0.0
        {
            octaves[start as usize] = Some(first_octave);
        }
        let count = count as i32;
        Self {
            octaves,
            amplitudes: amplitudes.to_vec(),
            first_input: power_of_two(first),
            first_value: power_of_two(count - 1) / (power_of_two(count) - 1.0),
        }
    }

    #[inline(always)]
    pub fn sample(&self, x: f32, y: f32, z: f32) -> f32 {
        let mut sum = 0.0;
        let (mut input, mut value) = (self.first_input, self.first_value);
        for (octave, amplitude) in self.octaves.iter().zip(&self.amplitudes) {
            if let Some(octave) = octave {
                sum += amplitude * octave.sample(x * input, y * input, z * input) * value;
            }
            input *= 2.0;
            value /= 2.0;
        }
        sum
    }
}

impl Octaves {
    /// `sample` at `LANES` points at once, each lane's the bits `sample` gives.
    #[inline(always)]
    pub fn sample_lanes(&self, x: &Lanes, y: &Lanes, z: &Lanes) -> Lanes {
        let mut sum = [0.0; LANES];
        let (mut input, mut value) = (self.first_input, self.first_value);
        for (octave, amplitude) in self.octaves.iter().zip(&self.amplitudes) {
            if let Some(octave) = octave {
                let scaled = |lanes: &Lanes| lanes.map(|at| at * input);
                let sampled = octave.sample_lanes(&scaled(x), &scaled(y), &scaled(z));
                for n in 0..LANES {
                    sum[n] += amplitude * sampled[n] * value;
                }
            }
            input *= 2.0;
            value /= 2.0;
        }
        sum
    }
}

fn used_span(amplitudes: &[f32]) -> f32 {
    let used = || amplitudes.iter().enumerate().filter(|(_, v)| **v != 0.0).map(|(i, _)| i);
    match (used().min(), used().max()) {
        (Some(low), Some(high)) => (high - low + 1) as f32,
        _ => 2.0,
    }
}

/// By repeated doubling, so rounding matches the original.
fn power_of_two(exponent: i32) -> f32 {
    let mut value = 1.0f32;
    for _ in 0..exponent.abs() {
        if exponent > 0 {
            value *= 2.0;
        } else {
            value /= 2.0;
        }
    }
    value
}

/// Two octave sets sampled at slightly different scales. Every named noise is one of these.
#[derive(Debug, Clone)]
pub struct Normal {
    a: Octaves,
    b: Octaves,
    value_factor: f32,
}

impl Normal {
    pub fn new(random: &mut Xoroshiro, first: i32, amplitudes: &[f32]) -> Self {
        let a = Octaves::new(random.fork(), first, amplitudes);
        let b = Octaves::new(random.fork(), first, amplitudes);

        let value_factor = (1.0f32 / 6.0) / (0.1 * (1.0 + 1.0 / used_span(amplitudes)));
        Self { a, b, value_factor }
    }

    /// Both octave sets come from one Mersenne Twister in turn.
    pub fn from_mt(random: &mut Mt, first: i32, amplitudes: &[f32]) -> Self {
        let a = Octaves::from_mt(random, first, amplitudes);
        let b = Octaves::from_mt(random, first, amplitudes);
        let value_factor = 0.166_666_67 / ((1.0 / used_span(amplitudes) + 1.0) * 0.1);
        Self { a, b, value_factor }
    }

    #[inline(always)]
    pub fn sample(&self, x: f32, y: f32, z: f32) -> f32 {
        let k = SECOND_INPUT_FACTOR;
        (self.a.sample(x, y, z) + self.b.sample(x * k, y * k, z * k)) * self.value_factor
    }

    /// `sample` at `LANES` points at once, each lane's the bits `sample` gives.
    #[inline(always)]
    pub fn sample_lanes(&self, x: &Lanes, y: &Lanes, z: &Lanes) -> Lanes {
        let k = SECOND_INPUT_FACTOR;
        let second = |lanes: &Lanes| lanes.map(|at| at * k);
        let a = self.a.sample_lanes(x, y, z);
        let b = self.b.sample_lanes(&second(x), &second(y), &second(z));
        std::array::from_fn(|n| (a[n] + b[n]) * self.value_factor)
    }

    /// `sample` at the first `count` points of a run, into `out`. What lies past them in the
    /// last lanes is sampled too and means nothing.
    #[inline(always)]
    pub fn sample_run<const N: usize>(
        &self,
        count: usize,
        x: &[f32; N],
        y: &[f32; N],
        z: &[f32; N],
        out: &mut [f32; N],
    ) {
        const { assert!(N % LANES == 0) };
        for at in (0..count).step_by(LANES) {
            let lanes = |run: &[f32; N]| -> Lanes { std::array::from_fn(|n| run[at + n]) };
            let sampled = self.sample_lanes(&lanes(x), &lanes(y), &lanes(z));
            out[at..at + LANES].copy_from_slice(&sampled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_amplitude_octaves_have_no_state() {
        let octaves = Octaves::new(Positional::new(1, 2), -2, &[1.0, 0.0, 1.0]);
        assert!(octaves.octaves[0].is_some());
        assert!(octaves.octaves[1].is_none());
    }

    #[test]
    fn value_factor_uses_the_span_of_used_octaves() {
        let noise = Normal::new(&mut Xoroshiro::new(1, 2), -2, &[0.0, 1.0, 1.0, 0.0]);
        assert_eq!(noise.value_factor, (1.0f32 / 6.0) / (0.1 * 1.5));
    }

    #[test]
    fn powers_of_two() {
        assert_eq!(power_of_two(-3), 0.125);
        assert_eq!(power_of_two(4), 16.0);
    }

    #[test]
    fn a_run_gives_each_point_the_bits_one_sample_does() {
        let noise = Normal::new(&mut Xoroshiro::new(9, 3), -8, &[1.0, 0.0, 2.0, 1.0]);
        let mut random = Mt::new(5);
        for round in 0..2_000 {
            let reach = [40.0, 5_000.0, 3.0e7, 2.0e9][round % 4];
            let mut run = || -> [f32; 48] { std::array::from_fn(|_| (random.float() - 0.5) * reach) };
            let (x, y, z) = (run(), run(), run());
            let count = 1 + round % 48;
            let mut out = [0.0; 48];
            noise.sample_run(count, &x, &y, &z, &mut out);
            for n in 0..count {
                assert_eq!(out[n].to_bits(), noise.sample(x[n], y[n], z[n]).to_bits());
            }
        }
    }

    #[test]
    fn normal_noise_is_deterministic() {
        let build = || Normal::new(&mut Xoroshiro::new(9, 3), -8, &[1.0, 1.0, 1.0]);
        assert_eq!(
            build().sample(1.5, 2.5, -3.5).to_bits(),
            build().sample(1.5, 2.5, -3.5).to_bits()
        );
    }
}
