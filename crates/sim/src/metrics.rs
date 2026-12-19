//! Numeric measurements of a simulation's state: how fast the particles move and how they
//! are grouped.
//!
//! These are how behaviour is judged without a window, so every definition is exact:
//!
//! - Nothing here draws a random number, reads a clock or changes the simulation.
//! - The arithmetic is `+ - * /` and `sqrt` only, all of which IEEE 754 rounds correctly, so
//!   the metrics add no platform-dependent operation to the core.
//! - Every value is 0 when there are no particles, and no value is ever NaN.

use crate::{NeighbourSearch, Params, Particles, Simulation, SpatialGrid};

/// How clusters are defined for [`measure`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricsConfig {
    /// Two particles are linked when their toroidal distance is strictly below this.
    ///
    /// A radius that is not greater than zero (including NaN) links nothing. An infinite
    /// radius links everything.
    pub link_radius: f32,
    /// A component counts as a cluster when it has at least this many particles.
    pub min_cluster_size: usize,
}

impl MetricsConfig {
    /// The default cluster definition for a rule set's parameters:
    /// `link_radius = 0.75 * r_repel` and `min_cluster_size = 10`.
    ///
    /// With `r_repel` of 0 the link radius is 0 and nothing clusters.
    pub fn for_params(params: &Params) -> MetricsConfig {
        MetricsConfig {
            link_radius: 0.75 * params.r_repel,
            min_cluster_size: 10,
        }
    }
}

/// The measurements of one state, from [`measure`].
#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    /// The number of particles measured.
    pub particles: usize,
    /// Mean of `sqrt(vx² + vy²)` over the particles.
    pub mean_speed: f64,
    /// Mean of `0.5 * (vx² + vy²)` over the particles: kinetic energy per particle at unit
    /// mass.
    pub mean_kinetic_energy: f64,
    /// The number of clusters: components with at least `min_cluster_size` particles.
    pub cluster_count: usize,
    /// The size of the largest component over the particle count. The largest component
    /// counts here even when it is too small to be a cluster.
    pub largest_cluster_fraction: f64,
    /// The share of particles that are in a cluster.
    pub clustered_fraction: f64,
    /// The mean size of the clusters; 0 when there are none.
    pub mean_cluster_size: f64,
    /// The size of every component, singletons included, largest first. A component is a
    /// connected set under "toroidal distance below `link_radius`", all colours together.
    pub component_sizes: Vec<u32>,
}

/// Measures the current state of `sim`.
///
/// The two velocity means are computed in `f64` and summed in index order. The cluster
/// figures come from connected components, which are integers and so do not depend on the
/// order of the particles at all; the velocity means depend on it only in their last bits.
///
/// The cost is one neighbour search with the link radius: close to one simulation step for
/// a link radius below `r_attract`, and an all-pairs pass when the radius is so large that
/// no grid helps (an infinite radius, or one above a third of the world).
///
/// # Panics
///
/// Panics if the simulation holds more than `u32::MAX` particles, because component sizes
/// are `u32`.
///
/// # Example
///
/// ```
/// use gameofme_sim::{MetricsConfig, Params, RuleSet, Simulation, SimError, World, measure};
///
/// let world = World::new(400.0, 300.0)?;
/// let rules = RuleSet::new(1, vec![0.0], Params::default())?;
/// let config = MetricsConfig::for_params(rules.params());
/// let sim = Simulation::from_seed(world, rules, 100, 1.0 / 60.0, 7)?;
///
/// let metrics = measure(&sim, &config);
/// assert_eq!(metrics.particles, 100);
/// assert_eq!(metrics.mean_speed, 0.0); // particles spawn at rest
/// assert_eq!(metrics.component_sizes.iter().sum::<u32>(), 100);
/// # Ok::<(), SimError>(())
/// ```
pub fn measure<N: NeighbourSearch>(sim: &Simulation<N>, config: &MetricsConfig) -> Metrics {
    let particles = sim.particles();
    let n = particles.len();
    if n == 0 {
        return Metrics {
            particles: 0,
            mean_speed: 0.0,
            mean_kinetic_energy: 0.0,
            cluster_count: 0,
            largest_cluster_fraction: 0.0,
            clustered_fraction: 0.0,
            mean_cluster_size: 0.0,
            component_sizes: Vec::new(),
        };
    }
    assert!(
        n as u64 <= u32::MAX as u64,
        "measure supports at most u32::MAX particles"
    );
    let count = n as f64;

    let mut speed_sum = 0.0f64;
    let mut energy_sum = 0.0f64;
    for v in particles.velocities() {
        let (vx, vy) = (v.x as f64, v.y as f64);
        let squared = vx * vx + vy * vy;
        speed_sum += squared.sqrt();
        energy_sum += 0.5 * squared;
    }

    let component_sizes = component_sizes(sim, config.link_radius);

    // The sizes are sorted largest first, so the clusters are a prefix.
    let mut cluster_count = 0usize;
    let mut clustered = 0u64;
    for &size in &component_sizes {
        if (size as usize) < config.min_cluster_size {
            break;
        }
        cluster_count += 1;
        clustered += size as u64;
    }
    let mean_cluster_size = if cluster_count == 0 {
        0.0
    } else {
        clustered as f64 / cluster_count as f64
    };

    Metrics {
        particles: n,
        mean_speed: speed_sum / count,
        mean_kinetic_energy: energy_sum / count,
        cluster_count,
        largest_cluster_fraction: component_sizes[0] as f64 / count,
        clustered_fraction: clustered as f64 / count,
        mean_cluster_size,
        component_sizes,
    }
}

/// Counts the components by size. Bin `k` counts the components whose size is in
/// `[2^k, 2^(k+1))`.
///
/// The length is 0 for no particles, otherwise `ilog2(particles) + 1`, so it depends only on
/// the particle count and histograms of different states of one run line up.
///
/// A size of 0 belongs to no bin and is not counted. Neither is a size at or above
/// `2^(ilog2(particles) + 1)`, the end of the last bin. A size above `particles` but below
/// that bound is counted in the last bin: with 5 particles there are 3 bins, a size of 7 is
/// counted in bin 2 and a size of 8 is dropped. Sizes from [`measure`] never exceed
/// `particles`, so this only matters for sizes built by hand.
pub fn size_histogram(component_sizes: &[u32], particles: usize) -> Vec<u32> {
    if particles == 0 {
        return Vec::new();
    }
    let mut bins = vec![0u32; particles.ilog2() as usize + 1];
    for &size in component_sizes {
        if size == 0 {
            continue;
        }
        if let Some(bin) = bins.get_mut(size.ilog2() as usize) {
            *bin += 1;
        }
    }
    bins
}

/// Counts the particles of each colour: entry `c` is the number of particles whose colour
/// index is `c`. One pass over the particles.
///
/// The length is always `colours`, so a colour with no particles has a 0 and the counts of
/// different states of one run line up. A particle whose colour index is `colours` or above
/// is not counted; particles held by a [`Simulation`] with `colours` colours have none, so
/// there the counts sum to the particle count.
pub fn colour_counts(particles: &Particles, colours: usize) -> Vec<u32> {
    let mut counts = vec![0u32; colours];
    for &colour in particles.colours() {
        if let Some(count) = counts.get_mut(usize::from(colour)) {
            *count += 1;
        }
    }
    counts
}

/// The mean energy of the particles of each colour: entry `c` is the sum of the energies of
/// the particles whose colour index is `c`, taken in particle order in `f64`, divided by
/// their number. One pass over the particles.
///
/// The length is always `colours`. A colour with no particle has 0.0, and every entry is 0.0
/// when the particles carry no energy ([`Particles::energy`] is empty: the rule set has no
/// energy rules). A particle whose colour index is `colours` or above is not counted, as in
/// [`colour_counts`].
pub fn mean_energy(particles: &Particles, colours: usize) -> Vec<f64> {
    let mut sums = vec![0.0_f64; colours];
    let mut counts = vec![0u32; colours];
    for (&colour, &energy) in particles.colours().iter().zip(particles.energy()) {
        if let Some(sum) = sums.get_mut(usize::from(colour)) {
            *sum += f64::from(energy);
            counts[usize::from(colour)] += 1;
        }
    }
    for (sum, &count) in sums.iter_mut().zip(&counts) {
        if count > 0 {
            *sum /= f64::from(count);
        }
    }
    sums
}

/// The size of every connected component under "toroidal distance below `link_radius`",
/// largest first. The simulation must hold between 1 and `u32::MAX` particles.
fn component_sizes<N: NeighbourSearch>(sim: &Simulation<N>, link_radius: f32) -> Vec<u32> {
    let world = sim.world();
    let positions = sim.particles().positions();
    let n = positions.len();

    // `!(x > 0.0)` is also true for NaN, which must link nothing.
    let links_nothing = link_radius.is_nan() || link_radius <= 0.0;
    if links_nothing {
        return vec![1; n];
    }

    let mut parent: Vec<u32> = (0..n as u32).collect();
    let link_squared = link_radius as f64 * link_radius as f64;

    // A simulation keeps its positions inside the world, which is what the grid's contract
    // needs to promise every pair closer than the radius.
    let mut grid = SpatialGrid::new();
    grid.prepare(world, positions, link_radius);
    for i in 0..n {
        grid.for_each_candidate(i, |j| {
            if j <= i {
                return;
            }
            let d = world.delta(positions[i], positions[j]);
            let (dx, dy) = (d.x as f64, d.y as f64);
            if dx * dx + dy * dy < link_squared {
                union(&mut parent, i as u32, j as u32);
            }
        });
    }

    let mut members = vec![0u32; n];
    for i in 0..n as u32 {
        members[find(&mut parent, i) as usize] += 1;
    }
    let mut sizes: Vec<u32> = members.into_iter().filter(|&size| size > 0).collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes
}

/// The representative of `i`'s set, halving the path on the way up.
fn find(parent: &mut [u32], mut i: u32) -> u32 {
    while parent[i as usize] != i {
        let grandparent = parent[parent[i as usize] as usize];
        parent[i as usize] = grandparent;
        i = grandparent;
    }
    i
}

/// Merges the sets of `a` and `b`. The smaller index becomes the representative, so the
/// structure does not depend on anything but the links.
fn union(parent: &mut [u32], a: u32, b: u32) {
    let (a, b) = (find(parent, a), find(parent, b));
    if a < b {
        parent[b as usize] = a;
    } else if b < a {
        parent[a as usize] = b;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AllPairs, Particles, Rng, RuleSet, Vec2, World};

    const DT: f32 = 1.0 / 60.0;

    /// Particles at rest at the origin with these colour indices.
    fn coloured(colours: &[u8]) -> Particles {
        let zeros = vec![Vec2::new(0.0, 0.0); colours.len()];
        Particles::new(zeros.clone(), zeros, colours.to_vec()).unwrap()
    }

    #[test]
    fn colour_counts_of_no_particles_are_all_zero() {
        assert_eq!(colour_counts(&Particles::default(), 3), vec![0, 0, 0]);
        assert_eq!(colour_counts(&Particles::default(), 0), Vec::<u32>::new());
    }

    #[test]
    fn colour_counts_of_one_colour_is_the_particle_count() {
        assert_eq!(colour_counts(&coloured(&[0, 0, 0, 0]), 1), vec![4]);
    }

    #[test]
    fn colour_counts_keep_a_zero_for_a_colour_with_no_particles() {
        // Colour 1 and colour 4 have no particles; the order of the particles does not matter.
        let particles = coloured(&[3, 0, 2, 0, 3, 3]);
        let counts = colour_counts(&particles, 5);
        assert_eq!(counts, vec![2, 0, 1, 3, 0]);
        assert_eq!(counts.iter().sum::<u32>() as usize, particles.len());
    }

    #[test]
    fn colour_counts_leave_out_a_colour_index_at_or_above_the_count() {
        assert_eq!(colour_counts(&coloured(&[0, 1, 2, 255, 1]), 2), vec![1, 2]);
        assert_eq!(colour_counts(&coloured(&[0, 1]), 0), Vec::<u32>::new());
    }

    #[test]
    fn colour_counts_of_a_spawn_sum_to_the_particle_count_and_do_not_change_with_steps() {
        let world = World::new(400.0, 300.0).unwrap();
        let rules = RuleSet::random(4, Params::default(), &mut Rng::new(5)).unwrap();
        let mut sim = Simulation::from_seed(world, rules, 500, DT, 9).unwrap();
        let before = colour_counts(sim.particles(), 4);
        assert_eq!(before.len(), 4);
        assert_eq!(before.iter().sum::<u32>(), 500);
        assert!(before.iter().all(|&count| count > 0), "{before:?}");
        for _ in 0..20 {
            sim.step();
        }
        assert_eq!(colour_counts(sim.particles(), 4), before);
    }

    /// A simulation at step 0 holding exactly these particles, one colour, no forces.
    fn state_with(
        width: f32,
        height: f32,
        positions: &[(f32, f32)],
        velocities: &[(f32, f32)],
    ) -> Simulation {
        assert_eq!(positions.len(), velocities.len());
        let world = World::new(width, height).unwrap();
        let rules = RuleSet::new(1, vec![0.0], Params::default()).unwrap();
        let to_vec = |pairs: &[(f32, f32)]| -> Vec<Vec2> {
            pairs.iter().map(|&(x, y)| Vec2::new(x, y)).collect()
        };
        let particles = Particles::new(
            to_vec(positions),
            to_vec(velocities),
            vec![0; positions.len()],
        )
        .unwrap();
        Simulation::new(world, rules, particles, DT).unwrap()
    }

    /// Particles at rest in a 1000 x 1000 world.
    fn at_rest(positions: &[(f32, f32)]) -> Simulation {
        state_with(
            1000.0,
            1000.0,
            positions,
            &vec![(0.0, 0.0); positions.len()],
        )
    }

    fn config(link_radius: f32, min_cluster_size: usize) -> MetricsConfig {
        MetricsConfig {
            link_radius,
            min_cluster_size,
        }
    }

    fn sizes(sim: &Simulation, link_radius: f32) -> Vec<u32> {
        measure(sim, &config(link_radius, 10)).component_sizes
    }

    /// `count` particles on a horizontal line, `spacing` apart, starting at `(x, y)`.
    fn chain(x: f32, y: f32, count: usize, spacing: f32) -> Vec<(f32, f32)> {
        (0..count).map(|k| (x + k as f32 * spacing, y)).collect()
    }

    /// 300 particles, 6 colours, random rules, after 200 steps in a 400 x 300 world.
    fn evolved(seed: u64) -> Simulation {
        let world = World::new(400.0, 300.0).unwrap();
        let mut rng = Rng::new(seed);
        let rules = RuleSet::random(6, Params::default(), &mut rng).unwrap();
        let particles = Particles::spawn_uniform(&world, 300, 6, &mut rng).unwrap();
        let mut sim = Simulation::new(world, rules, particles, DT).unwrap();
        for _ in 0..200 {
            sim.step();
        }
        sim
    }

    /// Component sizes by an all-pairs adjacency matrix and a flood fill: no grid, no
    /// union-find.
    fn brute_force_sizes(sim: &Simulation, link_radius: f32) -> Vec<u32> {
        let world = sim.world();
        let positions = sim.particles().positions();
        let n = positions.len();
        let link_squared = link_radius as f64 * link_radius as f64;
        let mut linked = vec![false; n * n];
        for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                let d = world.delta(positions[i], positions[j]);
                let squared = d.x as f64 * d.x as f64 + d.y as f64 * d.y as f64;
                linked[i * n + j] = squared < link_squared;
            }
        }
        let mut seen = vec![false; n];
        let mut sizes = Vec::new();
        for start in 0..n {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let mut stack = vec![start];
            let mut size = 0u32;
            while let Some(i) = stack.pop() {
                size += 1;
                for j in 0..n {
                    if linked[i * n + j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
            sizes.push(size);
        }
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        sizes
    }

    #[test]
    fn default_config_is_three_quarters_of_r_repel_and_ten() {
        let config = MetricsConfig::for_params(&Params::default());
        assert_eq!(config.link_radius, 18.75);
        assert_eq!(config.min_cluster_size, 10);

        let no_repulsion = Params {
            r_repel: 0.0,
            ..Params::default()
        };
        assert_eq!(MetricsConfig::for_params(&no_repulsion).link_radius, 0.0);
    }

    #[test]
    fn no_particles_measures_all_zeros() {
        let sim = at_rest(&[]);
        for link_radius in [18.75, 0.0, f32::NAN, f32::INFINITY] {
            for min_cluster_size in [0, 10] {
                let metrics = measure(&sim, &config(link_radius, min_cluster_size));
                assert_eq!(
                    metrics,
                    Metrics {
                        particles: 0,
                        mean_speed: 0.0,
                        mean_kinetic_energy: 0.0,
                        cluster_count: 0,
                        largest_cluster_fraction: 0.0,
                        clustered_fraction: 0.0,
                        mean_cluster_size: 0.0,
                        component_sizes: vec![],
                    }
                );
                assert_eq!(
                    size_histogram(&metrics.component_sizes, 0),
                    Vec::<u32>::new()
                );
            }
        }
    }

    #[test]
    fn one_particle_is_one_component_of_size_one() {
        let sim = at_rest(&[(5.0, 5.0)]);
        let metrics = measure(&sim, &config(18.75, 10));
        assert_eq!(
            metrics,
            Metrics {
                particles: 1,
                mean_speed: 0.0,
                mean_kinetic_energy: 0.0,
                cluster_count: 0,
                largest_cluster_fraction: 1.0,
                clustered_fraction: 0.0,
                mean_cluster_size: 0.0,
                component_sizes: vec![1],
            }
        );
        assert_eq!(size_histogram(&metrics.component_sizes, 1), [1]);

        // With a minimum of 1 the lone particle is a cluster.
        let metrics = measure(&sim, &config(18.75, 1));
        assert_eq!(metrics.cluster_count, 1);
        assert_eq!(metrics.clustered_fraction, 1.0);
        assert_eq!(metrics.mean_cluster_size, 1.0);
    }

    #[test]
    fn link_is_strictly_below_the_radius() {
        let sim = at_rest(&[(100.0, 100.0), (110.0, 100.0)]);
        assert_eq!(sizes(&sim, 10.0), [1, 1]);
        let just_above = f32::from_bits(10.0f32.to_bits() + 1);
        assert_eq!(sizes(&sim, just_above), [2]);
        let just_below = f32::from_bits(10.0f32.to_bits() - 1);
        assert_eq!(sizes(&sim, just_below), [1, 1]);

        // The same on the diagonal: (6, 8) is exactly 10 away.
        let sim = at_rest(&[(100.0, 100.0), (106.0, 108.0)]);
        assert_eq!(sizes(&sim, 10.0), [1, 1]);
        assert_eq!(sizes(&sim, just_above), [2]);
    }

    #[test]
    fn links_cross_the_seam_on_x_on_y_and_at_a_corner() {
        let still = [(0.0, 0.0); 2];
        let on_x = state_with(100.0, 100.0, &[(1.0, 50.0), (99.0, 50.0)], &still);
        assert_eq!(sizes(&on_x, 5.0), [2]);
        let on_y = state_with(100.0, 100.0, &[(50.0, 1.0), (50.0, 99.0)], &still);
        assert_eq!(sizes(&on_y, 5.0), [2]);
        let corner = state_with(100.0, 100.0, &[(1.0, 1.0), (99.0, 99.0)], &still);
        assert_eq!(sizes(&corner, 5.0), [2]);

        // The distances are 2, 2 and sqrt(8), so a radius of 2 links none of them.
        assert_eq!(sizes(&on_x, 2.0), [1, 1]);
        assert_eq!(sizes(&on_y, 2.0), [1, 1]);
        assert_eq!(sizes(&corner, 2.0), [1, 1]);
    }

    /// The two-particle seam states above are too small for the grid to use cells, so this
    /// repeats them with enough far-apart bystanders that it does.
    #[test]
    fn links_cross_the_seam_when_the_grid_uses_cells() {
        let mut positions = vec![
            (1.0, 500.0),
            (999.0, 500.0),
            (300.0, 1.0),
            (300.0, 999.0),
            (1.0, 1.0),
            (999.0, 999.0),
        ];
        // A 9 x 9 lattice 100 apart, well away from the edges and from each other.
        for row in 0..9 {
            for col in 0..9 {
                positions.push((150.0 + col as f32 * 100.0, 100.0 + row as f32 * 100.0));
            }
        }
        let sim = at_rest(&positions);

        let mut grid = SpatialGrid::new();
        grid.prepare(sim.world(), sim.particles().positions(), 5.0);
        assert_ne!(grid.cells(), (1, 1), "the grid must use cells here");

        let mut expected = vec![2, 2, 2];
        expected.extend([1; 81]);
        assert_eq!(sizes(&sim, 5.0), expected);
    }

    #[test]
    fn a_chain_is_one_component_until_its_middle_is_removed() {
        let mut positions = chain(100.0, 100.0, 12, 4.0);
        let sim = at_rest(&positions);
        assert_eq!(sizes(&sim, 5.0), [12]);
        // Neighbours are exactly 4 apart, so a radius of 4 links none of them.
        assert_eq!(sizes(&sim, 4.0), [1; 12]);

        positions.remove(6);
        assert_eq!(sizes(&at_rest(&positions), 5.0), [6, 5]);
    }

    #[test]
    fn minimum_size_decides_what_counts_as_a_cluster() {
        let mut positions = chain(100.0, 100.0, 9, 4.0);
        positions.extend(chain(100.0, 500.0, 10, 4.0));
        let sim = at_rest(&positions);

        let metrics = measure(&sim, &config(5.0, 10));
        assert_eq!(metrics.particles, 19);
        assert_eq!(metrics.component_sizes, [10, 9]);
        assert_eq!(metrics.cluster_count, 1);
        assert_eq!(metrics.clustered_fraction, 10.0 / 19.0);
        assert_eq!(metrics.largest_cluster_fraction, 10.0 / 19.0);
        assert_eq!(metrics.mean_cluster_size, 10.0);

        let metrics = measure(&sim, &config(5.0, 9));
        assert_eq!(metrics.cluster_count, 2);
        assert_eq!(metrics.clustered_fraction, 1.0);
        assert_eq!(metrics.mean_cluster_size, 9.5);

        // Nothing reaches 11, but the largest component is still reported.
        let metrics = measure(&sim, &config(5.0, 11));
        assert_eq!(metrics.cluster_count, 0);
        assert_eq!(metrics.clustered_fraction, 0.0);
        assert_eq!(metrics.mean_cluster_size, 0.0);
        assert_eq!(metrics.largest_cluster_fraction, 10.0 / 19.0);

        // A minimum of 0 counts every component.
        let metrics = measure(&sim, &config(5.0, 0));
        assert_eq!(metrics.cluster_count, 2);
    }

    #[test]
    fn velocity_means_are_exact() {
        let sim = state_with(
            1000.0,
            1000.0,
            &[(100.0, 100.0), (500.0, 500.0)],
            &[(3.0, 4.0), (0.0, 0.0)],
        );
        let metrics = measure(&sim, &config(5.0, 10));
        assert_eq!(metrics.mean_speed, 2.5);
        assert_eq!(metrics.mean_kinetic_energy, 6.25);

        // Direction does not matter, only magnitude.
        let sim = state_with(
            1000.0,
            1000.0,
            &[(100.0, 100.0), (500.0, 500.0)],
            &[(-3.0, 4.0), (0.0, -5.0)],
        );
        let metrics = measure(&sim, &config(5.0, 10));
        assert_eq!(metrics.mean_speed, 5.0);
        assert_eq!(metrics.mean_kinetic_energy, 12.5);
    }

    #[test]
    fn velocity_means_stay_finite_at_the_largest_velocities() {
        let sim = state_with(
            1000.0,
            1000.0,
            &[(100.0, 100.0), (500.0, 500.0)],
            &[(f32::MAX, f32::MAX), (-f32::MAX, f32::MAX)],
        );
        let metrics = measure(&sim, &config(5.0, 10));
        assert!(metrics.mean_speed.is_finite());
        assert!(metrics.mean_kinetic_energy.is_finite());
        let max = f32::MAX as f64;
        assert_eq!(metrics.mean_kinetic_energy, max * max);
    }

    #[test]
    fn permuting_the_particles_changes_nothing_but_the_last_bits_of_the_means() {
        let sim = evolved(11);
        let config = MetricsConfig::for_params(sim.rules().params());
        let original = measure(&sim, &config);
        assert!(original.mean_speed > 0.0, "the state must be moving");
        assert!(
            original.component_sizes[0] > 1 && original.component_sizes.len() > 1,
            "the state must have structure: {:?}",
            original.component_sizes
        );

        let n = sim.particles().len();
        let reversed: Vec<usize> = (0..n).rev().collect();
        let mut shuffled: Vec<usize> = (0..n).collect();
        let mut rng = Rng::new(99);
        for k in (1..n).rev() {
            shuffled.swap(k, rng.next_below(k as u32 + 1) as usize);
        }
        assert_ne!(shuffled, (0..n).collect::<Vec<_>>());

        for order in [reversed, shuffled] {
            let pick =
                |values: &[Vec2]| -> Vec<Vec2> { order.iter().map(|&k| values[k]).collect() };
            let particles = Particles::new(
                pick(sim.particles().positions()),
                pick(sim.particles().velocities()),
                order
                    .iter()
                    .map(|&k| sim.particles().colours()[k])
                    .collect(),
            )
            .unwrap();
            let permuted =
                Simulation::new(*sim.world(), sim.rules().clone(), particles, DT).unwrap();
            let metrics = measure(&permuted, &config);

            assert_eq!(metrics.component_sizes, original.component_sizes);
            assert_eq!(metrics.cluster_count, original.cluster_count);
            assert_eq!(metrics.clustered_fraction, original.clustered_fraction);
            assert_eq!(
                metrics.largest_cluster_fraction,
                original.largest_cluster_fraction
            );
            assert_eq!(metrics.mean_cluster_size, original.mean_cluster_size);
            let close = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs();
            assert!(close(metrics.mean_speed, original.mean_speed));
            assert!(close(
                metrics.mean_kinetic_energy,
                original.mean_kinetic_energy
            ));
        }
    }

    #[test]
    fn zero_negative_and_nan_radii_link_nothing() {
        // Two coincident particles and one a hair away: the closest pairs there can be.
        let sim = at_rest(&[(100.0, 100.0), (100.0, 100.0), (100.0, 100.00001)]);
        for link_radius in [0.0, -0.0, -1.0, f32::NEG_INFINITY, f32::NAN] {
            let metrics = measure(&sim, &config(link_radius, 1));
            assert_eq!(metrics.component_sizes, [1, 1, 1], "radius {link_radius}");
            assert_eq!(metrics.largest_cluster_fraction, 1.0 / 3.0);
        }
    }

    #[test]
    fn coincident_particles_link_under_any_positive_radius() {
        let sim = at_rest(&[(100.0, 100.0), (100.0, 100.0), (700.0, 700.0)]);
        for link_radius in [f32::from_bits(1), f32::MIN_POSITIVE, 1e-3, 5.0] {
            assert_eq!(sizes(&sim, link_radius), [2, 1], "radius {link_radius}");
        }
    }

    #[test]
    fn an_infinite_radius_links_everything() {
        let sim = evolved(3);
        assert_eq!(sizes(&sim, f32::INFINITY), [300]);
        assert_eq!(sizes(&sim, f32::MAX), [300]);
    }

    #[test]
    fn component_sizes_match_a_brute_force_flood_fill() {
        // 140 and 250 are above a third of the 400 x 300 world on one or both axes, where
        // the grid falls back to fewer cells or to none.
        let radii = [2.0, 5.0, 10.0, 18.75, 25.0, 40.0, 60.0, 101.0, 140.0, 250.0];
        let mut distinct = std::collections::BTreeSet::new();
        for seed in [1, 2, 3] {
            let sim = evolved(seed);
            for link_radius in radii {
                let measured = sizes(&sim, link_radius);
                assert_eq!(
                    measured,
                    brute_force_sizes(&sim, link_radius),
                    "seed {seed}, radius {link_radius}"
                );
                assert_eq!(measured.iter().sum::<u32>(), 300);
                distinct.insert(measured);
            }
        }
        // The comparison would be empty if every radius gave all singletons or one blob.
        assert!(
            distinct.len() >= 10,
            "only {} distinct results",
            distinct.len()
        );
    }

    #[test]
    fn measure_does_not_depend_on_the_simulations_own_search() {
        let grid = evolved(5);
        let all_pairs = Simulation::with_search(
            *grid.world(),
            grid.rules().clone(),
            grid.particles().clone(),
            DT,
            AllPairs::default(),
        )
        .unwrap();
        let config = MetricsConfig::for_params(grid.rules().params());
        assert_eq!(measure(&grid, &config), measure(&all_pairs, &config));
    }

    #[test]
    fn measuring_twice_gives_the_same_bits_and_leaves_the_simulation_alone() {
        let sim = evolved(7);
        let before = sim.particles().clone();
        let config = MetricsConfig::for_params(sim.rules().params());
        let first = measure(&sim, &config);
        let second = measure(&sim, &config);
        assert_eq!(first.mean_speed.to_bits(), second.mean_speed.to_bits());
        assert_eq!(
            first.mean_kinetic_energy.to_bits(),
            second.mean_kinetic_energy.to_bits()
        );
        assert_eq!(first, second);
        assert_eq!(sim.particles(), &before);
        assert_eq!(sim.step_count(), 200);
    }

    #[test]
    fn derived_figures_are_consistent_on_an_evolved_state() {
        let sim = evolved(2);
        let metrics = measure(&sim, &config(18.75, 10));
        let sizes = &metrics.component_sizes;
        assert!(sizes.windows(2).all(|pair| pair[0] >= pair[1]));
        let clusters: Vec<u32> = sizes.iter().copied().filter(|&s| s >= 10).collect();
        let clustered: u32 = clusters.iter().sum();
        assert_eq!(metrics.cluster_count, clusters.len());
        assert_eq!(metrics.clustered_fraction, clustered as f64 / 300.0);
        assert_eq!(metrics.largest_cluster_fraction, sizes[0] as f64 / 300.0);
        if !clusters.is_empty() {
            assert_eq!(
                metrics.mean_cluster_size,
                clustered as f64 / clusters.len() as f64
            );
        }
        let histogram = size_histogram(sizes, metrics.particles);
        assert_eq!(histogram.len(), 9); // ilog2(300) = 8
        assert_eq!(histogram.iter().sum::<u32>() as usize, sizes.len());
    }

    #[test]
    fn histogram_bins_are_powers_of_two() {
        assert_eq!(size_histogram(&[1, 1, 2, 3, 4, 7, 8], 26), [2, 2, 2, 1, 0]);
        // Order of the sizes does not matter.
        assert_eq!(size_histogram(&[8, 7, 4, 3, 2, 1, 1], 26), [2, 2, 2, 1, 0]);
    }

    #[test]
    fn histogram_length_follows_the_particle_count() {
        assert_eq!(size_histogram(&[], 0), Vec::<u32>::new());
        assert_eq!(size_histogram(&[5], 0), Vec::<u32>::new());
        assert_eq!(size_histogram(&[1], 1), [1]);
        assert_eq!(size_histogram(&[], 1), [0]);
        assert_eq!(size_histogram(&[3], 3), [0, 1]);
        assert_eq!(size_histogram(&[4], 4), [0, 0, 1]);
        assert_eq!(size_histogram(&[1000], 1000).len(), 10);
        assert_eq!(size_histogram(&[1000], 1000)[9], 1);
        assert_eq!(size_histogram(&[1023, 1], 1024).len(), 11);
        assert_eq!(size_histogram(&[1024], 1024)[10], 1);
    }

    #[test]
    fn histogram_ignores_sizes_that_fit_no_bin() {
        // Zero is not a size, and 16 cannot be a component of 5 particles.
        assert_eq!(size_histogram(&[0, 16, 4, 1], 5), [1, 0, 1]);
        assert_eq!(size_histogram(&[u32::MAX], 1), [0]);
    }
}
