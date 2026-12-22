//! Where a new world's spawn goes, as BDS's overworld picks it (Helix d8017f9): a column whose
//! climate is inland and away from the river band, near 0, 0. Each column scores its distance
//! from 0, 0 squared plus its climate miss shifted up 22 bits, so any column that fits beats any
//! that doesn't. Rings around 0, 0 from 512 to 2048 blocks out, then finer ones around the best
//! point from 32 to 512, and the lowest score wins. Only the climate is read, no chunks.

use super::climate::Climate;
use super::terrain::Shape;

/// The x10000 units of the biome search's climate.
const FULL: i64 = 10000;
/// Inland: continentalness from -0.1099.
const INLAND: i64 = -1099;
/// Weirdness outside -0.1599..0.1599, off the river band.
const WEIRD: i64 = 1599;

const COARSE_STEP: i32 = 512;
const COARSE_LAST: i32 = 2048;
const FINE_STEP: i32 = 32;
const FINE_LAST: i32 = 512;
/// Puts the climate miss above any distance.
const CLIMATE_SHIFT: u32 = 22;

/// The two climates aimed for, each [min, max] of temperature, humidity, continentalness,
/// erosion, depth (the surface, 0) and weirdness, either side of the river band.
const TARGETS: [[[i64; 2]; 6]; 2] = [
    [[-FULL, FULL], [-FULL, FULL], [INLAND, FULL], [-FULL, FULL], [0, 0], [-FULL, -WEIRD]],
    [[-FULL, FULL], [-FULL, FULL], [INLAND, FULL], [-FULL, FULL], [0, 0], [WEIRD, FULL]],
];

/// The x and z of a new world's spawn; its height is found later.
pub fn spawn_position(climate: &Climate, shape: &Shape) -> (i32, i32) {
    let score = |x: i32, z: i32| {
        // BDS squares in 32 bits.
        let distance =
            (x as u32).wrapping_mul(x as u32).wrapping_add((z as u32).wrapping_mul(z as u32));
        i64::from(distance) + (miss(climate, shape, x, z) << CLIMATE_SHIFT)
    };
    let best = (0, 0, score(0, 0));
    let best = rings(&score, (0, 0), COARSE_STEP, COARSE_LAST, best);
    let (x, z, _) = rings(&score, (best.0, best.1), FINE_STEP, FINE_LAST, best);
    (x, z)
}

/// The best point on rings around a centre, from `step` to `last` blocks out, `step` apart and
/// with points about `step` apart along each.
fn rings(
    score: &impl Fn(i32, i32) -> i64,
    (cx, cz): (i32, i32),
    step: i32,
    last: i32,
    mut best: (i32, i32, i64),
) -> (i32, i32, i64) {
    let full_turn = std::f64::consts::TAU as f32;
    let (mut angle, mut radius) = (0.0f32, step);
    while radius <= last {
        let x = cx + (f64::from(angle).sin() as f32 * radius as f32) as i32;
        let z = cz + (f64::from(angle).cos() as f32 * radius as f32) as i32;
        let found = score(x, z);
        if found < best.2 {
            best = (x, z, found);
        }
        let next = (f64::from(step) / f64::from(radius as f32)) as f32 + angle;
        if next > full_turn {
            (angle, radius) = (0.0, radius + step);
        } else {
            angle = next;
        }
    }
    best
}

/// How far a column's climate is from the nearer target: the sum of squared distances outside
/// each range.
fn miss(climate: &Climate, shape: &Shape, x: i32, z: i32) -> i64 {
    let column = climate.column(shape, x >> 2, z >> 2);
    let c = column.climate;
    // BDS passes the climate through a float on the way to the search.
    let point = [c[0], c[1], c[2], c[3], 0, c[4]]
        .map(|value| (f64::from((value as f64 / FULL as f64) as f32) * FULL as f64) as i64);
    TARGETS
        .iter()
        .map(|target| {
            point
                .iter()
                .zip(target)
                .map(|(&value, &[low, high])| {
                    let off = if value > high { value - high } else { (low - value).max(0) };
                    off * off
                })
                .sum::<i64>()
        })
        .min()
        .unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overworld::WorldNoises;

    #[test]
    fn new_worlds_spawn_where_bds_put_them() {
        // Three worlds BDS 1.26.60 made (probe fx/ps): each seed from StartGame, the spawn from
        // the first Respawn and, for the second, the world spawn its later Respawn named.
        for (seed, spawn) in [
            (4_884_397_594_304_029_593, (-83, -41)),
            (-6_876_316_691_919_270_445, (29, 14)),
            (-4_814_497_829_988_951_542, (0, 0)),
        ] {
            let climate = WorldNoises::new(seed).climate;
            assert_eq!(spawn_position(&climate, &Shape::default()), spawn, "seed {seed}");
        }
    }
}
