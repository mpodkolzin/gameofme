//! The neighbour-search seam, and the all-pairs search that serves as the reference.

use crate::{Vec2, World};

/// Finds the candidate neighbours of a particle.
///
/// # Contract
///
/// After `prepare(world, positions, radius)`, an implementation of
/// `for_each_candidate(i, visit)` must:
///
/// - visit every `j != i` whose `world.delta` distance from `i` is below `radius`;
/// - visit each `j` at most once, and it may visit extra `j` that are further away;
/// - visit in **strictly ascending `j`**.
///
/// The "every near neighbour" guarantee assumes that every position is inside the world,
/// `[0, width) x [0, height)`; for positions outside it only the other two rules hold.
///
/// `i` must be below the number of positions given to `prepare`. Passing a larger `i` is a
/// caller error: an implementation may panic or visit arbitrary candidates.
///
/// The step applies the exact distance test and the force itself, so every implementation
/// shares the per-pair arithmetic. The ascending-order rule is what makes the force sums
/// bit-identical between implementations: float addition is not associative, so two searches
/// that visit the same neighbours in different orders would diverge.
pub trait NeighbourSearch {
    /// Called once per step, before any query, with the positions the step reads.
    fn prepare(&mut self, world: &World, positions: &[Vec2], radius: f32);

    /// Calls `visit(j)` for candidate neighbours of particle `i`.
    fn for_each_candidate<F: FnMut(usize)>(&self, i: usize, visit: F);
}

/// The naive search: every other particle is a candidate. Quadratic, and the oracle that
/// faster searches are compared against.
#[derive(Debug, Clone, Default)]
pub struct AllPairs {
    len: usize,
}

impl NeighbourSearch for AllPairs {
    fn prepare(&mut self, _world: &World, positions: &[Vec2], _radius: f32) {
        self.len = positions.len();
    }

    fn for_each_candidate<F: FnMut(usize)>(&self, i: usize, mut visit: F) {
        for j in 0..self.len {
            if j != i {
                visit(j);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates(search: &AllPairs, i: usize) -> Vec<usize> {
        let mut seen = Vec::new();
        search.for_each_candidate(i, |j| seen.push(j));
        seen
    }

    fn prepared(count: usize) -> AllPairs {
        let world = World::new(100.0, 100.0).unwrap();
        let positions: Vec<Vec2> = (0..count).map(|k| Vec2::new(k as f32, 0.0)).collect();
        let mut search = AllPairs::default();
        search.prepare(&world, &positions, 10.0);
        search
    }

    #[test]
    fn all_pairs_visits_everyone_else_in_ascending_order() {
        let search = prepared(5);
        assert_eq!(candidates(&search, 0), [1, 2, 3, 4]);
        assert_eq!(candidates(&search, 1), [0, 2, 3, 4]);
        assert_eq!(candidates(&search, 2), [0, 1, 3, 4]);
        assert_eq!(candidates(&search, 3), [0, 1, 2, 4]);
        assert_eq!(candidates(&search, 4), [0, 1, 2, 3]);
    }

    #[test]
    fn all_pairs_with_no_positions_visits_nothing() {
        assert_eq!(candidates(&prepared(0), 0), []);
    }

    #[test]
    fn all_pairs_with_one_position_visits_nothing() {
        assert_eq!(candidates(&prepared(1), 0), []);
    }

    #[test]
    fn all_pairs_before_prepare_visits_nothing() {
        assert_eq!(candidates(&AllPairs::default(), 0), []);
    }

    #[test]
    fn prepare_replaces_the_previous_length() {
        let world = World::new(100.0, 100.0).unwrap();
        let mut search = prepared(5);
        search.prepare(&world, &[Vec2::ZERO; 2], 10.0);
        assert_eq!(candidates(&search, 0), [1]);
        assert_eq!(candidates(&search, 1), [0]);
    }
}
