//! The three terrain splines.

use std::sync::Arc;

use super::spline::{Input, Point, Spline};
use Input::{Continents, Erosion, PeaksValleys, Weirdness};

const OFFSET_BIAS: f32 = -0.50375;
const MOUNTAIN_CUTOFF: f32 = -0.7;

#[derive(Debug)]
pub struct Shape {
    offset: Spline,
    factor: Spline,
    jaggedness: Spline,
}

impl Default for Shape {
    fn default() -> Self {
        Self { offset: offset_spline(), factor: factor_spline(), jaggedness: jaggedness_spline() }
    }
}

impl Shape {
    /// The terrain height offset.
    pub fn offset(&self, point: &Point) -> f32 {
        self.offset.eval(point) + OFFSET_BIAS
    }

    /// How steeply density falls with height.
    pub fn factor(&self, point: &Point) -> f32 {
        self.factor.eval(point)
    }

    /// How strongly the jagged noise applies.
    pub fn jaggedness(&self, point: &Point) -> f32 {
        self.jaggedness.eval(point)
    }
}

/// Folds weirdness into the peaks and valleys value.
pub fn peaks_valleys(weirdness: f32) -> f32 {
    -((weirdness.abs() - 0.666_666_7).abs() - 0.333_333_34) * 3.0
}

fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

fn offset_spline() -> Spline {
    let beach = erosion_offset([-0.15, 0.0, 0.0, 0.1, 0.0, -0.03], false, false).shared();
    let low = erosion_offset([-0.1, 0.03, 0.1, 0.1, 0.01, -0.03], false, false).shared();
    let mid = erosion_offset([-0.1, 0.03, 0.1, 0.7, 0.01, -0.03], true, true).shared();
    let high = erosion_offset([-0.05, 0.03, 0.1, 1.0, 0.01, 0.01], true, true).shared();
    Spline::new(Continents)
        .add(-1.1, 0.044)
        .add(-1.02, -0.2222)
        .add(-0.51, -0.2222)
        .add(-0.44, -0.12)
        .add(-0.18, -0.12)
        .add_spline(-0.16, &beach)
        .add_spline(-0.15, &beach)
        .add_spline(-0.1, &low)
        .add_spline(0.25, &mid)
        .add_spline(1.0, &high)
}

fn erosion_offset(p: [f32; 6], extended: bool, saddle: bool) -> Spline {
    let [p1, p2, p3, p4, p5, p6] = p;
    let s1 = mountain_ridge(lerp(p4, 0.6, 1.5), saddle).shared();
    let s2 = mountain_ridge(lerp(p4, 0.6, 1.0), saddle).shared();
    let s3 = mountain_ridge(p4, saddle).shared();
    let s4 = ridge(p1 - 0.15, 0.5 * p4, lerp(0.5, 0.5, 0.5) * p4, 0.5 * p4, 0.6 * p4, 0.5).shared();
    let s5 = ridge(p1, p5 * p4, p2 * p4, 0.5 * p4, 0.6 * p4, 0.5).shared();
    let s6 = ridge(p1, p5, p5, p2, p3, 0.5).shared();
    let s7 = ridge(p1, p5, p5, p2, p3, 0.5).shared();
    let s8 = Spline::new(PeaksValleys).add(-1.0, p1).add_spline(-0.4, &s6).add(0.0, p3 + 0.07);
    let s8 = s8.shared();
    let s9 = ridge(-0.02, p6, p6, p2, p3, 0.0).shared();

    let mut spline = Spline::new(Erosion)
        .add_spline(-0.85, &s1)
        .add_spline(-0.7, &s2)
        .add_spline(-0.4, &s3)
        .add_spline(-0.35, &s4)
        .add_spline(-0.1, &s5)
        .add_spline(0.2, &s6);
    if extended {
        spline = spline
            .add_spline(0.4, &s7)
            .add_spline(0.45, &s8)
            .add_spline(0.55, &s8)
            .add_spline(0.58, &s7);
    }
    spline.add_spline(0.7, &s9)
}

fn ridge(valley: f32, low: f32, mid: f32, high: f32, peak: f32, min_slope: f32) -> Spline {
    let d1 = (0.5 * (low - valley)).max(min_slope);
    let d2 = 5.0 * (mid - low);
    Spline::new(PeaksValleys)
        .add_sloped(-1.0, valley, d1)
        .add_sloped(-0.4, low, d1.min(d2))
        .add_sloped(0.0, mid, d2)
        .add_sloped(0.4, high, 2.0 * (high - mid))
        .add_sloped(1.0, peak, 0.7 * (peak - high))
}

fn mountain_continentalness(pv: f32, magnitude: f32) -> f32 {
    let f5 = 1.0 - (1.0 - magnitude) * 0.5;
    let f6 = 0.5 * (1.0 - magnitude);
    let value = (pv + 1.17) * 0.460_829_47 * f5 - f6;
    if pv < MOUNTAIN_CUTOFF { value.max(-0.2222) } else { value.max(0.0) }
}

fn mountain_zero_point(magnitude: f32) -> f32 {
    let f3 = 1.0 - (1.0 - magnitude) * 0.5;
    let f4 = 0.5 * (1.0 - magnitude);
    f4 / (0.460_829_47 * f3) - 1.17
}

fn slope(a: f32, b: f32, x0: f32, x1: f32) -> f32 {
    (b - a) / (x1 - x0)
}

fn mountain_ridge(magnitude: f32, saddle: bool) -> Spline {
    let spline = Spline::new(PeaksValleys);
    let low = mountain_continentalness(-1.0, magnitude);
    let high = mountain_continentalness(1.0, magnitude);
    let zero = mountain_zero_point(magnitude);

    if -0.65 < zero && zero < 1.0 {
        let at_65 = mountain_continentalness(-0.65, magnitude);
        let at_75 = mountain_continentalness(-0.75, magnitude);
        let at_zero = mountain_continentalness(zero, magnitude);
        let rise = slope(at_zero, high, zero, 1.0);
        return spline
            .add_sloped(-1.0, low, slope(low, at_75, -1.0, -0.75))
            .add(-0.75, at_75)
            .add(-0.65, at_65)
            .add(zero - 0.01, at_zero)
            .add_sloped(zero, at_zero, rise)
            .add_sloped(1.0, high, rise);
    }

    let rise = slope(low, high, -1.0, 1.0);
    let spline = if saddle {
        spline.add(-1.0, low.max(0.2)).add_sloped(0.0, lerp(0.5, low, high), rise)
    } else {
        spline.add_sloped(-1.0, low, rise)
    };
    spline.add_sloped(1.0, high, rise)
}

fn factor_spline() -> Spline {
    Spline::new(Continents)
        .add(-0.19, 3.95)
        .add_spline(-0.15, &erosion_factor(6.25, true).shared())
        .add_spline(-0.1, &erosion_factor(5.47, true).shared())
        .add_spline(0.03, &erosion_factor(5.08, true).shared())
        .add_spline(0.06, &erosion_factor(4.69, false).shared())
}

fn erosion_factor(value: f32, flat: bool) -> Spline {
    let base = Spline::new(Weirdness).add(-0.2, 6.3).add(0.2, value).shared();
    let down = Spline::new(Weirdness).add(-0.05, 6.3).add(0.05, 2.67).shared();
    let up = Spline::new(Weirdness).add(-0.05, 2.67).add(0.05, 6.3).shared();
    let spline = Spline::new(Erosion)
        .add_spline(-0.6, &base)
        .add_spline(-0.5, &down)
        .add_spline(-0.35, &base)
        .add_spline(-0.25, &base)
        .add_spline(-0.1, &up)
        .add_spline(0.03, &base);

    if flat {
        let a = Spline::new(Weirdness).add(0.0, value).add(0.1, 0.625).shared();
        let b = Spline::new(PeaksValleys).add(-0.9, value).add_spline(-0.69, &a).shared();
        return spline.add(0.35, value).add_spline(0.45, &b).add_spline(0.55, &b).add(0.62, value);
    }
    let c = Spline::new(PeaksValleys).add_spline(-0.7, &base).add(-0.15, 1.37).shared();
    let d = Spline::new(PeaksValleys).add_spline(0.45, &base).add(0.7, 1.56).shared();
    spline
        .add_spline(0.05, &d)
        .add_spline(0.4, &d)
        .add_spline(0.45, &c)
        .add_spline(0.55, &c)
        .add(0.58, value)
}

fn jaggedness_spline() -> Spline {
    Spline::new(Continents)
        .add(-0.11, 0.0)
        .add_spline(0.03, &erosion_jaggedness(1.0, 0.5, 0.0, 0.0).shared())
        .add_spline(0.65, &erosion_jaggedness(1.0, 1.0, 1.0, 0.0).shared())
}

fn erosion_jaggedness(a: f32, b: f32, c: f32, d: f32) -> Spline {
    let first = ridge_jaggedness(a, c).shared();
    let second = ridge_jaggedness(b, d).shared();
    Spline::new(Erosion)
        .add_spline(-1.0, &first)
        .add_spline(-0.78, &second)
        .add_spline(-0.5775, &second)
        .add(-0.375, 0.0)
}

fn ridge_jaggedness(high: f32, mid: f32) -> Spline {
    let low_end = peaks_valleys(0.4);
    let high_end = peaks_valleys(0.566_666_66);
    let middle = (low_end + high_end) / 2.0;
    let spline = Spline::new(PeaksValleys).add(low_end, 0.0);
    let spline = add_jagged(spline, middle, mid);
    add_jagged(spline, 1.0, high)
}

fn add_jagged(spline: Spline, location: f32, amount: f32) -> Spline {
    if amount > 0.0 {
        spline.add_spline(location, &weirdness_jaggedness(amount))
    } else {
        spline.add(location, 0.0)
    }
}

fn weirdness_jaggedness(amount: f32) -> Arc<Spline> {
    Spline::new(Weirdness).add(-0.01, 0.63 * amount).add(0.01, 0.3 * amount).shared()
}
