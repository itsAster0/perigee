//! From fractions of a pixel to whole ones.

use crate::LayoutFault;

/// Nothing real is this large, and sums of a few such values still fit.
pub(crate) const MAX_PX: f64 = (1 << 24) as f64;

/// Halves are common: two equal children of an odd parent meet at one. Sums of `f32` land a
/// little to either side of them, so the limit sits slightly below the half. Then neighbours
/// that meet at a half agree on it.
const ROUND_UP_FROM: f64 = 0.5 - 1.0 / 256.0;

/// An edge closer than this to a neighbour's is the same edge, reached by another sum.
const SAME: f64 = 1.0 / 64.0;

/// An absolute edge and its whole pixel.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Edge {
    at: f64,
    pub px: i32,
}

impl Edge {
    pub fn new(at: f64) -> Result<Self, LayoutFault> {
        Ok(Self { at, px: edge(at)? })
    }

    /// The other end of something with a whole size.
    pub fn plus(self, size: f64) -> Result<Self, LayoutFault> {
        let end = Self::new(self.at + size)?;
        Ok(Self {
            px: self.px.saturating_add(size as i32),
            ..end
        })
    }

    /// Takes the pixel of a neighbouring edge if they touch.
    pub fn touching(at: f64, neighbour: Self) -> Result<Self, LayoutFault> {
        if (at - neighbour.at).abs() < SAME {
            Ok(Self {
                at,
                px: neighbour.px,
            })
        } else {
            Self::new(at)
        }
    }
}

fn edge(position: f64) -> Result<i32, LayoutFault> {
    // Also false for NaN.
    if position.abs() <= MAX_PX {
        Ok(nearest(position))
    } else {
        Err(LayoutFault::OutOfRange)
    }
}

/// For lengths that don't have a place yet.
pub(crate) fn nearest(length: f64) -> i32 {
    if !length.is_finite() {
        return 0;
    }
    (length + (1.0 - ROUND_UP_FROM)).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_round_one_way_despite_noise() {
        for base in [0.5, 100.5, 1079.5] {
            let up = nearest(base);
            assert_eq!(f64::from(up), base + 0.5);
            assert_eq!(nearest(base - 1e-4), up);
            assert_eq!(nearest(base + 1e-4), up);
        }
        assert_eq!(nearest(-0.5), 0);
        assert_eq!((nearest(2.0), nearest(2.4), nearest(-2.4)), (2, 2, -2));
    }

    #[test]
    fn touching_edges_share_a_pixel() {
        let limit = 10.0 + ROUND_UP_FROM;
        let end = Edge::new(limit - 1e-5).expect("in range");
        let start = Edge::touching(limit + 1e-5, end).expect("in range");
        assert_eq!((end.px, start.px), (10, 10));
        let apart = Edge::touching(limit + 0.1, end).expect("in range");
        assert_eq!(apart.px, 11);
    }

    #[test]
    fn whole_lengths_keep_their_size_anywhere() {
        for step in 0..1000 {
            let start = f64::from(step) * 0.381;
            let [a, b] = [start, start + 37.0].map(nearest);
            assert_eq!(b - a, 37);
        }
    }

    #[test]
    fn impossible_positions_are_refused() {
        for position in [f64::NAN, f64::INFINITY, -2.0 * MAX_PX] {
            assert_eq!(edge(position), Err(LayoutFault::OutOfRange));
        }
    }
}
