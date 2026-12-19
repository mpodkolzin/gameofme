//! Step-time benchmark: the spatial grid against the all-pairs reference.
//!
//! ```bash
//! cargo bench -p gameofme-sim --bench step
//! ```
//!
//! Cargo passes `--bench` to this binary, and only then does it run the full benchmark.
//! Without the flag (for example under `cargo test --all-targets`) it runs a smoke pass of 200
//! particles and a few steps. Other arguments are ignored.
//!
//! This is a separate target that links the library, so reading the clock here does not make
//! the library read one.

use std::time::Instant;

use gameofme_sim::{
    AllPairs, Conversion, ConversionSet, NeighbourSearch, Params, Particles, Rng, RuleSet,
    Simulation, SpatialGrid, World,
};

const SEED: u64 = 1;
const COLOURS: usize = 6;
const DT: f32 = 1.0 / 60.0;
/// Steps with the grid before anything is timed, so the particles have clustered.
const WARM_UP_STEPS: u32 = 300;
/// World area per particle in the constant-density table: the app's 1600 x 900 over 1,000.
const AREA_PER_PARTICLE: f64 = 1440.0;
/// One frame at 60 Hz, in milliseconds.
const FRAME_MS: f64 = 1000.0 / 60.0;

/// How many steps to run for one row. Every all-pairs step is also a twin check, so
/// `grid_steps` must not be smaller than `all_pairs_steps`.
#[derive(Debug, Clone, Copy)]
struct Plan {
    warm_up: u32,
    grid_steps: usize,
    all_pairs_steps: usize,
}

/// The timed step counts from the design: fewer steps as each one gets slower.
fn plan_for(particles: usize) -> Plan {
    let (grid_steps, all_pairs_steps) = match particles {
        0..=1000 => (300, 60),
        1001..=2000 => (200, 30),
        2001..=5000 => (100, 10),
        _ => (30, 3),
    };
    Plan {
        warm_up: WARM_UP_STEPS,
        grid_steps,
        all_pairs_steps,
    }
}

/// One line of a table.
#[derive(Debug, Clone, Copy)]
struct Row {
    particles: usize,
    width: f32,
    height: f32,
    cells: (usize, usize),
    grid_ms: f64,
    all_pairs_ms: f64,
}

/// A 16:9 world holding `particles` at [`AREA_PER_PARTICLE`]. 1,000 gives exactly 1600 x 900.
fn constant_density_world(particles: usize) -> (f32, f32) {
    let width = (particles as f64 * AREA_PER_PARTICLE * 16.0 / 9.0).sqrt();
    (width as f32, (width * 9.0 / 16.0) as f32)
}

/// A cycle through all six colours: each colour turns the next into itself with a chance of
/// 0.05 per step inside a radius of 25 (`r_repel`). Every particle can be converted, so every
/// particle takes the conversion path: the dearest case for a given radius.
fn full_cycle() -> ConversionSet {
    let rules = (0..COLOURS)
        .map(|by| Conversion {
            by,
            from: (by + 1) % COLOURS,
            to: by,
            probability: 0.05,
            gain: 0.0,
        })
        .collect();
    ConversionSet::new(25.0, rules).expect("benchmark conversions are valid")
}

/// Builds a simulation the way the app does: rules are drawn before the spawn. The
/// conversions, if any, are added to the drawn rules and take no draw.
fn build(
    particles: usize,
    width: f32,
    height: f32,
    conversions: Option<ConversionSet>,
) -> Simulation<SpatialGrid> {
    let world = World::new(width, height).expect("benchmark world sizes are valid");
    let mut rng = Rng::new(SEED);
    let rules = RuleSet::random(COLOURS, Params::default(), &mut rng)
        .expect("benchmark rule parameters are valid")
        .with_conversions(conversions)
        .expect("benchmark conversions fit the rules");
    let particles = Particles::spawn_uniform(&world, particles, COLOURS, &mut rng)
        .expect("benchmark spawn parameters are valid");
    Simulation::new(world, rules, particles, DT).expect("benchmark timestep is valid")
}

/// Panics unless the two particle sets are the same bit for bit.
fn assert_same_state(grid: &Particles, all_pairs: &Particles, context: &str) {
    let bits = |p: &Particles| -> Vec<u32> {
        p.positions()
            .iter()
            .chain(p.velocities())
            .flat_map(|v| [v.x.to_bits(), v.y.to_bits()])
            .collect()
    };
    assert!(
        grid.colours() == all_pairs.colours() && bits(grid) == bits(all_pairs),
        "grid and all-pairs states differ: {context}"
    );
}

/// Runs one step and returns how long it took, in milliseconds.
fn timed_step<N: NeighbourSearch>(sim: &mut Simulation<N>) -> f64 {
    let start = Instant::now();
    sim.step();
    start.elapsed().as_secs_f64() * 1000.0
}

fn median(mut samples: Vec<f64>) -> f64 {
    assert!(!samples.is_empty(), "no samples to take a median of");
    samples.sort_by(f64::total_cmp);
    let mid = samples.len() / 2;
    if samples.len() % 2 == 1 {
        samples[mid]
    } else {
        (samples[mid - 1] + samples[mid]) / 2.0
    }
}

/// Warms a grid simulation up, builds an all-pairs twin from the warmed state, and times
/// both. The twin's steps are interleaved with the grid's first steps and the states are
/// compared after each, so both columns are known to be the same work.
fn measure(particles: usize, width: f32, height: f32, plan: Plan) -> Row {
    measure_with(particles, width, height, plan, None)
}

/// [`measure`] with conversions added to the rules.
///
/// A conversion draw depends on the step count, and a twin built from the warmed state starts
/// counting at 0. So with conversions the grid simulation is rebuilt from the warmed state as
/// well: both then have step count 0 and chance seed 0, and the twin check covers the draws.
/// Without conversions the grid simulation is the one that was warmed up, as before.
fn measure_with(
    particles: usize,
    width: f32,
    height: f32,
    plan: Plan,
    conversions: Option<ConversionSet>,
) -> Row {
    assert!(plan.grid_steps >= plan.all_pairs_steps);
    let rebuild = conversions.is_some();
    let mut grid = build(particles, width, height, conversions);
    for _ in 0..plan.warm_up {
        grid.step();
    }
    if rebuild {
        grid = Simulation::new(
            *grid.world(),
            grid.rules().clone(),
            grid.particles().clone(),
            grid.dt(),
        )
        .expect("a running simulation's parts build a simulation");
    }

    let mut all_pairs = Simulation::with_search(
        *grid.world(),
        grid.rules().clone(),
        grid.particles().clone(),
        grid.dt(),
        AllPairs::default(),
    )
    .expect("a running simulation's parts build a twin");

    // `Simulation` does not expose its search, so read the layout from a probe prepared with
    // the same inputs. The layout depends only on the sizes, which do not change.
    let mut probe = SpatialGrid::new();
    probe.prepare(
        grid.world(),
        grid.particles().positions(),
        grid.rules().params().r_attract,
    );

    let mut grid_samples = Vec::with_capacity(plan.grid_steps);
    let mut all_pairs_samples = Vec::with_capacity(plan.all_pairs_steps);
    for step in 1..=plan.grid_steps {
        grid_samples.push(timed_step(&mut grid));
        if step <= plan.all_pairs_steps {
            all_pairs_samples.push(timed_step(&mut all_pairs));
            assert_same_state(
                grid.particles(),
                all_pairs.particles(),
                &format!("{particles} particles in {width}x{height}, step {step} after warm-up"),
            );
        }
    }

    Row {
        particles,
        width,
        height,
        cells: probe.cells(),
        grid_ms: median(grid_samples),
        all_pairs_ms: median(all_pairs_samples),
    }
}

/// Milliseconds with about three significant figures.
fn ms(value: f64) -> String {
    if value < 10.0 {
        format!("{value:.2}")
    } else if value < 100.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    }
}

fn print_header() {
    println!(
        "{:>9}  {:<11}  {:<7}  {:>12}  {:>17}  {:>8}  {:>10}",
        "particles",
        "world",
        "cells",
        "grid ms/step",
        "all-pairs ms/step",
        "speed-up",
        "of 16.7 ms"
    );
}

fn print_row(row: &Row) {
    let world = format!("{:.0}x{:.0}", row.width, row.height);
    let cells = format!("{}x{}", row.cells.0, row.cells.1);
    let ratio = row.all_pairs_ms / row.grid_ms;
    let speed_up = if ratio < 10.0 {
        format!("{ratio:.1}x")
    } else {
        format!("{ratio:.0}x")
    };
    let of_frame = format!("{:.0}%", row.grid_ms / FRAME_MS * 100.0);
    println!(
        "{:>9}  {:<11}  {:<7}  {:>12}  {:>17}  {:>8}  {:>10}",
        row.particles,
        world,
        cells,
        ms(row.grid_ms),
        ms(row.all_pairs_ms),
        speed_up,
        of_frame
    );
}

fn full_benchmark() {
    let started = Instant::now();

    println!(
        "constant density (1,440 world units^2 per particle, 16:9), seed {SEED}, \
         after {WARM_UP_STEPS} warm-up steps"
    );
    print_header();
    for particles in [1000, 5000, 20000] {
        let (width, height) = constant_density_world(particles);
        print_row(&measure(particles, width, height, plan_for(particles)));
    }

    println!();
    println!(
        "fixed world 1600x900 (the app's default), seed {SEED}, \
         after {WARM_UP_STEPS} warm-up steps"
    );
    print_header();
    for particles in [1000, 2000, 5000] {
        print_row(&measure(particles, 1600.0, 900.0, plan_for(particles)));
    }

    println!();
    println!(
        "fixed world 1600x900 with conversions (a six-colour cycle, contact radius 25, \
         probability 0.05), seed {SEED}, after {WARM_UP_STEPS} warm-up steps"
    );
    print_header();
    for particles in [1000, 2000, 5000] {
        let row = measure_with(
            particles,
            1600.0,
            900.0,
            plan_for(particles),
            Some(full_cycle()),
        );
        print_row(&row);
    }

    println!();
    println!("total run time {:.1} s", started.elapsed().as_secs_f64());
}

/// A pass small enough to finish at once in any profile. It still runs the twin check.
fn smoke_pass() {
    let particles = 200;
    let (width, height) = constant_density_world(particles);
    let plan = Plan {
        warm_up: 5,
        grid_steps: 3,
        all_pairs_steps: 3,
    };
    let row = measure(particles, width, height, plan);
    measure_with(particles, width, height, plan, Some(full_cycle()));
    println!(
        "step bench smoke pass: {} particles, {}x{} cells, grid and all-pairs agree over {} \
         steps, with and without conversions (run `cargo bench -p gameofme-sim --bench step` \
         for timings)",
        row.particles, row.cells.0, row.cells.1, plan.all_pairs_steps
    );
}

fn main() {
    if std::env::args().any(|arg| arg == "--bench") {
        full_benchmark();
    } else {
        smoke_pass();
    }
}
