//! Cubic splines whose points can themselves be splines over another input.

use std::sync::Arc;

/// The values a spline can read.
#[derive(Debug, Clone, Copy, Default)]
pub struct Point {
    pub continents: f32,
    pub erosion: f32,
    pub weirdness: f32,
    pub peaks_valleys: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Input {
    Continents,
    Erosion,
    Weirdness,
    PeaksValleys,
}

impl Input {
    fn of(self, point: &Point) -> f32 {
        match self {
            Self::Continents => point.continents,
            Self::Erosion => point.erosion,
            Self::Weirdness => point.weirdness,
            Self::PeaksValleys => point.peaks_valleys,
        }
    }
}

#[derive(Debug)]
enum Value {
    Constant(f32),
    Spline(Arc<Spline>),
}

#[derive(Debug)]
struct Knot {
    location: f32,
    value: Value,
    derivative: f32,
}

/// Outside its first and last knots, a spline continues in a straight line.
#[derive(Debug)]
pub(super) struct Spline {
    input: Input,
    knots: Vec<Knot>,
}

impl Spline {
    pub(super) fn new(input: Input) -> Self {
        Self { input, knots: Vec::new() }
    }

    pub(super) fn add(self, location: f32, value: f32) -> Self {
        self.add_sloped(location, value, 0.0)
    }

    pub(super) fn add_sloped(mut self, location: f32, value: f32, derivative: f32) -> Self {
        self.knots.push(Knot { location, value: Value::Constant(value), derivative });
        self
    }

    pub(super) fn add_spline(mut self, location: f32, value: &Arc<Self>) -> Self {
        let value = Value::Spline(value.clone());
        self.knots.push(Knot { location, value, derivative: 0.0 });
        self
    }

    pub(super) fn shared(self) -> Arc<Self> {
        Arc::new(self)
    }

    fn value_at(&self, index: usize, point: &Point) -> f32 {
        match &self.knots[index].value {
            Value::Constant(value) => *value,
            Value::Spline(spline) => spline.eval(point),
        }
    }

    pub(super) fn eval(&self, point: &Point) -> f32 {
        let count = self.knots.len();
        if count == 0 {
            return 0.0;
        }
        let x = self.input.of(point);
        let after = self.knots.partition_point(|knot| knot.location <= x);
        if after == 0 {
            return self.extend(x, 0, point);
        }
        if after == count {
            return self.extend(x, count - 1, point);
        }
        let (i, j) = (after - 1, after);
        let (x0, x1) = (self.knots[i].location, self.knots[j].location);
        let t = (x - x0) / (x1 - x0);
        let (v0, v1) = (self.value_at(i, point), self.value_at(j, point));
        let (d0, d1) = (self.knots[i].derivative, self.knots[j].derivative);
        let a = d0 * (x1 - x0) - (v1 - v0);
        let b = -d1 * (x1 - x0) + (v1 - v0);
        v0 + t * (v1 - v0) + t * (1.0 - t) * (a + t * (b - a))
    }

    fn extend(&self, x: f32, index: usize, point: &Point) -> f32 {
        let value = self.value_at(index, point);
        let knot = &self.knots[index];
        if knot.derivative != 0.0 {
            return value + knot.derivative * (x - knot.location);
        }
        value
    }
}
