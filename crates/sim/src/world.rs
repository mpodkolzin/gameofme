//! The toroidal world: its size, wrapping, and shortest displacement across the seam.

use crate::{SimError, Vec2};

/// A rectangular world whose opposite edges are joined.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct World {
    width: f32,
    height: f32,
}

impl World {
    /// Builds a world. Both sizes must be normal numbers (so not NaN, infinite, zero or
    /// subnormal), greater than zero and at most `f32::MAX / 4`, so that sums of a position
    /// and a displacement cannot overflow.
    ///
    /// Returns `InvalidWorld` naming the first bad size: `"width"` is checked before
    /// `"height"`.
    pub fn new(width: f32, height: f32) -> Result<World, SimError> {
        for (field, value) in [("width", width), ("height", height)] {
            if !(value.is_normal() && value > 0.0 && value <= f32::MAX / 4.0) {
                return Err(SimError::InvalidWorld { field, value });
            }
        }
        Ok(World { width, height })
    }

    /// The world's width.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// The world's height.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// Maps any finite point into `[0, width) x [0, height)`.
    pub fn wrap(&self, p: Vec2) -> Vec2 {
        Vec2::new(wrap_axis(p.x, self.width), wrap_axis(p.y, self.height))
    }

    /// The shortest displacement from `from` to `to` across the torus, for points already
    /// inside the world. Exactly antisymmetric: `delta(a, b) == -delta(b, a)`.
    pub fn delta(&self, from: Vec2, to: Vec2) -> Vec2 {
        Vec2::new(
            delta_axis(from.x, to.x, self.width),
            delta_axis(from.y, to.y, self.height),
        )
    }
}

/// Wraps one coordinate. The operation order is fixed by the design (section 1.3).
fn wrap_axis(x: f32, w: f32) -> f32 {
    let r = x % w;
    let r = if r < 0.0 { r + w } else { r };
    // A tiny negative `x` gives `r + w == w` after rounding, so `w` itself maps to 0.
    if r >= w { 0.0 } else { r }
}

/// Shortest displacement on one axis. The operation order is fixed by the design (1.3).
fn delta_axis(from: f32, to: f32, w: f32) -> f32 {
    let mut d = to - from;
    if d > w * 0.5 {
        d -= w;
    } else if d < -(w * 0.5) {
        d += w;
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;

    fn world() -> World {
        World::new(100.0, 60.0).unwrap()
    }

    fn assert_in_bounds(w: &World, p: Vec2) {
        assert!(p.x >= 0.0 && p.x < w.width(), "x = {} out of bounds", p.x);
        assert!(p.y >= 0.0 && p.y < w.height(), "y = {} out of bounds", p.y);
    }

    #[test]
    fn new_stores_the_size() {
        let w = world();
        assert_eq!(w.width(), 100.0);
        assert_eq!(w.height(), 60.0);
    }

    #[test]
    fn new_accepts_the_largest_allowed_size() {
        assert!(World::new(f32::MAX / 4.0, f32::MIN_POSITIVE).is_ok());
    }

    #[test]
    fn new_rejects_bad_sizes() {
        for bad in [
            0.0,
            -0.0,
            -1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MAX / 2.0,
        ] {
            // The payload can be NaN, which is not equal to itself, so compare by bits.
            assert!(matches!(
                World::new(bad, 10.0),
                Err(SimError::InvalidWorld { field: "width", value })
                    if value.to_bits() == bad.to_bits()
            ));
            assert!(matches!(
                World::new(10.0, bad),
                Err(SimError::InvalidWorld { field: "height", value })
                    if value.to_bits() == bad.to_bits()
            ));
        }
    }

    #[test]
    fn new_rejects_subnormal_sizes_and_accepts_the_smallest_normal() {
        let largest_subnormal = f32::from_bits(0x007F_FFFF);
        assert!(largest_subnormal > 0.0 && !largest_subnormal.is_normal());
        for bad in [f32::from_bits(1), 1e-40, largest_subnormal] {
            assert_eq!(
                World::new(bad, 10.0),
                Err(SimError::InvalidWorld {
                    field: "width",
                    value: bad
                }),
                "width = {bad:e}"
            );
            assert_eq!(
                World::new(10.0, bad),
                Err(SimError::InvalidWorld {
                    field: "height",
                    value: bad
                }),
                "height = {bad:e}"
            );
        }
        let smallest = World::new(f32::MIN_POSITIVE, f32::MIN_POSITIVE).unwrap();
        assert_eq!(smallest.width(), f32::MIN_POSITIVE);
        assert_eq!(smallest.height(), f32::MIN_POSITIVE);
        assert!(World::new(f32::MIN_POSITIVE, 10.0).is_ok());
        assert!(World::new(10.0, f32::MIN_POSITIVE).is_ok());
    }

    #[test]
    fn new_reports_the_width_when_both_sizes_are_bad() {
        assert_eq!(
            World::new(-1.0, -2.0),
            Err(SimError::InvalidWorld {
                field: "width",
                value: -1.0
            })
        );
        assert_eq!(
            World::new(5.0, -2.0),
            Err(SimError::InvalidWorld {
                field: "height",
                value: -2.0
            })
        );
        let message = World::new(5.0, -2.0).unwrap_err().to_string();
        assert!(
            message.contains("height") && message.contains("-2.0"),
            "{message:?}"
        );
    }

    #[test]
    fn wrap_leaves_interior_points_alone() {
        let w = world();
        assert_eq!(w.wrap(Vec2::new(0.0, 0.0)), Vec2::new(0.0, 0.0));
        assert_eq!(w.wrap(Vec2::new(42.5, 59.5)), Vec2::new(42.5, 59.5));
    }

    #[test]
    fn wrap_of_tiny_negative_lands_in_bounds() {
        let w = world();
        // -1e-9 + 100 rounds to exactly 100, which must become 0, not stay at the edge.
        let p = w.wrap(Vec2::new(-1e-9, -1e-9));
        assert_in_bounds(&w, p);
        assert_eq!(p, Vec2::new(0.0, 0.0));
    }

    #[test]
    fn wrap_of_exactly_the_size_is_zero() {
        let w = world();
        assert_eq!(w.wrap(Vec2::new(100.0, 60.0)), Vec2::new(0.0, 0.0));
    }

    #[test]
    fn wrap_one_past_each_edge() {
        let w = world();
        assert_eq!(w.wrap(Vec2::new(101.0, 61.0)), Vec2::new(1.0, 1.0));
        assert_eq!(w.wrap(Vec2::new(-101.0, -61.0)), Vec2::new(99.0, 59.0));
    }

    #[test]
    fn wrap_of_extreme_values_lands_in_bounds() {
        let w = world();
        for v in [
            f32::MAX,
            -f32::MAX,
            1e30,
            -1e30,
            f32::MIN_POSITIVE,
            -f32::MIN_POSITIVE,
            -0.0,
        ] {
            assert_in_bounds(&w, w.wrap(Vec2::new(v, v)));
        }
    }

    #[test]
    fn wrap_stays_in_bounds_for_random_points_in_tiny_and_huge_worlds() {
        let mut rng = Rng::new(21);
        for size in [1e-3_f32, 1.0, 100.0, 1e30] {
            let w = World::new(size, size).unwrap();
            for _ in 0..500 {
                let x = (rng.next_f32() * 6.0 - 3.0) * size;
                let y = (rng.next_f32() * 6.0 - 3.0) * size;
                assert_in_bounds(&w, w.wrap(Vec2::new(x, y)));
            }
        }
    }

    #[test]
    fn delta_inside_the_world_is_plain_subtraction() {
        let w = world();
        assert_eq!(
            w.delta(Vec2::new(10.0, 10.0), Vec2::new(30.0, 5.0)),
            Vec2::new(20.0, -5.0)
        );
    }

    #[test]
    fn delta_across_the_seam_takes_the_short_way() {
        let w = world();
        let a = Vec2::new(99.0, 59.0);
        let b = Vec2::new(1.0, 1.0);
        assert_eq!(w.delta(a, b), Vec2::new(2.0, 2.0));
        assert_eq!(w.delta(b, a), Vec2::new(-2.0, -2.0));
    }

    #[test]
    fn delta_is_never_longer_than_half_the_world() {
        let w = world();
        let mut rng = Rng::new(8);
        for _ in 0..500 {
            let a = Vec2::new(rng.next_f32() * 100.0, rng.next_f32() * 60.0);
            let b = Vec2::new(rng.next_f32() * 100.0, rng.next_f32() * 60.0);
            let d = w.delta(a, b);
            assert!(d.x.abs() <= 50.0 && d.y.abs() <= 30.0, "{d:?}");
        }
    }

    #[test]
    fn delta_is_exactly_antisymmetric() {
        let w = world();
        let mut rng = Rng::new(9);
        for _ in 0..500 {
            let a = Vec2::new(rng.next_f32() * 100.0, rng.next_f32() * 60.0);
            let b = Vec2::new(rng.next_f32() * 100.0, rng.next_f32() * 60.0);
            let ab = w.delta(a, b);
            let ba = w.delta(b, a);
            assert_eq!(ab.x, -ba.x, "a = {a:?}, b = {b:?}");
            assert_eq!(ab.y, -ba.y, "a = {a:?}, b = {b:?}");
        }
    }
}
