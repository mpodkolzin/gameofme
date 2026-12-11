//! A minimal two-component vector.
//!
//! The core owns this type instead of using `glam` so that its arithmetic cannot change
//! underneath it when the front end changes its dependencies. It deliberately has no
//! `length()`: squaring `f32` components overflows, and the step does its lengths explicitly.

use std::ops::{Add, AddAssign, Mul, Sub};

/// A 2D vector of `f32`. `#[repr(C)]` so a slice of them can be handed to a renderer as is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    /// The zero vector.
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };

    /// Builds a vector from its components.
    pub const fn new(x: f32, y: f32) -> Vec2 {
        Vec2 { x, y }
    }

    /// True when both components are finite (neither NaN nor infinite).
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

impl Add for Vec2 {
    type Output = Vec2;

    fn add(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for Vec2 {
    type Output = Vec2;

    fn sub(self, rhs: Vec2) -> Vec2 {
        Vec2::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, rhs: Vec2) {
        self.x += rhs.x;
        self.y += rhs.y;
    }
}

impl Mul<f32> for Vec2 {
    type Output = Vec2;

    fn mul(self, rhs: f32) -> Vec2 {
        Vec2::new(self.x * rhs, self.y * rhs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_and_default_agree() {
        assert_eq!(Vec2::ZERO, Vec2::new(0.0, 0.0));
        assert_eq!(Vec2::default(), Vec2::ZERO);
    }

    #[test]
    fn add_is_componentwise() {
        assert_eq!(
            Vec2::new(1.0, 2.0) + Vec2::new(10.0, -20.0),
            Vec2::new(11.0, -18.0)
        );
    }

    #[test]
    fn sub_is_componentwise() {
        assert_eq!(
            Vec2::new(1.0, 2.0) - Vec2::new(10.0, -20.0),
            Vec2::new(-9.0, 22.0)
        );
    }

    #[test]
    fn add_assign_matches_add() {
        let mut v = Vec2::new(1.5, -2.5);
        v += Vec2::new(0.25, 0.5);
        assert_eq!(v, Vec2::new(1.75, -2.0));
    }

    #[test]
    fn mul_scales_both_components() {
        assert_eq!(Vec2::new(1.5, -2.0) * 4.0, Vec2::new(6.0, -8.0));
    }

    #[test]
    fn is_finite_rejects_nan_and_infinity_in_either_component() {
        assert!(Vec2::new(1.0, -1.0).is_finite());
        assert!(Vec2::new(f32::MAX, -f32::MAX).is_finite());
        assert!(!Vec2::new(f32::NAN, 0.0).is_finite());
        assert!(!Vec2::new(0.0, f32::NAN).is_finite());
        assert!(!Vec2::new(f32::INFINITY, 0.0).is_finite());
        assert!(!Vec2::new(0.0, f32::NEG_INFINITY).is_finite());
    }
}
