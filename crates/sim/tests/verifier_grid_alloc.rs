//! Allocation checks added by the verifier of milestone 3. Public API only.
//!
//! This file has its own global allocator, which is why it is a separate test target. The
//! allocator counts requests made by the current thread while that thread has counting
//! switched on, so tests running in parallel do not see each other's allocations.
//!
//! The `unsafe` here is the minimum a `GlobalAlloc` needs and only forwards to the system
//! allocator. It is test scaffolding; the library itself stays free of `unsafe`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use gameofme_sim::{NeighbourSearch, Params, Particles, Rng, RuleSet, Simulation, SpatialGrid};
use gameofme_sim::{Vec2, World};

const DT: f32 = 1.0 / 60.0;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static REQUESTS: Cell<usize> = const { Cell::new(0) };
    static LARGEST: Cell<usize> = const { Cell::new(0) };
}

struct CountingAllocator;

fn record(size: usize) {
    // `try_with` so a thread that is shutting down cannot panic inside the allocator.
    let on = COUNTING.try_with(Cell::get).unwrap_or(false);
    if on {
        let _ = REQUESTS.try_with(|n| n.set(n.get() + 1));
        let _ = LARGEST.try_with(|n| n.set(n.get().max(size)));
    }
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Runs `work` and returns how many allocation requests (including reallocations) this thread
/// made during it, and the size in bytes of the largest.
fn counted(work: impl FnOnce()) -> (usize, usize) {
    REQUESTS.with(|n| n.set(0));
    LARGEST.with(|n| n.set(0));
    COUNTING.with(|on| on.set(true));
    work();
    COUNTING.with(|on| on.set(false));
    (REQUESTS.with(Cell::get), LARGEST.with(Cell::get))
}

fn params_with_radius(radius: f32) -> Params {
    Params {
        r_repel: radius / 3.0,
        r_peak: radius / 3.0 * 2.0,
        r_attract: radius,
        ..Params::default()
    }
}

fn simulation(width: f32, height: f32, count: usize, radius: f32, seed: u64) -> Simulation {
    let world = World::new(width, height).unwrap();
    let mut rng = Rng::new(seed);
    let rules = RuleSet::random(6, params_with_radius(radius), &mut rng).unwrap();
    let particles = Particles::spawn_uniform(&world, count, 6, &mut rng).unwrap();
    Simulation::new(world, rules, particles, DT).unwrap()
}

#[test]
fn the_counter_sees_allocations() {
    let (requests, largest) = counted(|| {
        let v = vec![0u8; 5000];
        std::hint::black_box(&v);
    });
    assert!(requests >= 1, "the counting allocator is not installed");
    assert!(largest >= 5000);
    let (requests, _) = counted(|| {
        std::hint::black_box(1 + 1);
    });
    assert_eq!(requests, 0);
}

#[test]
fn steady_state_steps_do_not_allocate() {
    // The app's default, a strip, a 3 x 3 grid, the fallback, and a zero radius.
    for (width, height, count, radius) in [
        (1600.0, 900.0, 1000, 75.0),
        (2000.0, 100.0, 400, 75.0),
        (226.0, 226.0, 300, 75.0),
        (200.0, 200.0, 300, 75.0),
        (500.0, 400.0, 400, 0.0),
    ] {
        let label = format!("{width} x {height}, {count} particles, radius {radius}");
        let mut sim = simulation(width, height, count, radius, 5);

        // The first step sizes the buffers, so it must allocate: the test is not vacuous.
        let (first, _) = counted(|| sim.step());
        assert!(first >= 1, "{label}: the first step allocated nothing");

        let (later, _) = counted(|| {
            for _ in 0..200 {
                sim.step();
            }
        });
        assert_eq!(later, 0, "{label}: {later} allocations in 200 later steps");
        assert_eq!(sim.step_count(), 201);
    }
}

#[test]
fn radius_changes_allocate_only_when_the_grid_grows() {
    let mut sim = simulation(1600.0, 900.0, 1000, 75.0, 6);
    let rules = sim.rules().clone();
    let with_radius = |radius: f32| {
        RuleSet::new(
            rules.colours(),
            rules.matrix().to_vec(),
            params_with_radius(radius),
        )
        .unwrap()
    };
    sim.step();

    // A smaller radius means more cells than ever before: the offsets may grow once.
    let finer = with_radius(20.0);
    let coarse = with_radius(75.0);
    let fallback = with_radius(1000.0);
    sim.set_rules(finer.clone()).unwrap();
    sim.step();

    // After that, nothing seen before allocates again: back to the coarse grid, to the
    // fallback, and to the fine grid once more.
    let (requests, _) = counted(|| {
        for _ in 0..20 {
            sim.step();
        }
    });
    assert_eq!(requests, 0, "steps at the finer radius");
    for (name, next) in [
        ("coarse", &coarse),
        ("fallback", &fallback),
        ("finer", &finer),
        ("coarse again", &coarse),
    ] {
        sim.set_rules(next.clone()).unwrap();
        let (requests, _) = counted(|| {
            for _ in 0..20 {
                sim.step();
            }
        });
        assert_eq!(requests, 0, "steps after switching to {name}");
    }
}

#[test]
fn repeated_prepare_and_traversal_do_not_allocate() {
    let world = World::new(1600.0, 900.0).unwrap();
    let mut rng = Rng::new(8);
    let mut positions: Vec<Vec2> = (0..2000)
        .map(|_| Vec2::new(rng.next_f32() * 1600.0, rng.next_f32() * 900.0))
        .collect();
    let mut grid = SpatialGrid::new();
    grid.prepare(&world, &positions, 75.0);
    let (nx, ny) = grid.cells();
    assert!(nx >= 20 && ny >= 10, "{nx} x {ny}");

    let mut visited = 0usize;
    let (requests, _) = counted(|| {
        for round in 0..50 {
            for p in positions.iter_mut() {
                *p = world.wrap(Vec2::new(p.x + 13.0, p.y + 7.0 + round as f32));
            }
            grid.prepare(&world, &positions, 75.0);
            for i in 0..positions.len() {
                grid.for_each_candidate(i, |_| visited += 1);
            }
        }
    });
    assert_eq!(requests, 0);
    assert!(
        visited > 50 * 2000 * 10,
        "only {visited} candidates visited"
    );
}

/// Design 5: no hostile `prepare` may allocate in the hundreds of megabytes. The cap of 2^20
/// cells is 4 MiB of offsets; 20,000 positions are 80 kB per index array.
#[test]
fn hostile_prepare_calls_stay_small() {
    let (big, small) = (f32::MAX / 4.0, f32::MIN_POSITIVE);
    let radii = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        0.0,
        1e-45,
        f32::MIN_POSITIVE,
        1e-30,
        75.0,
        f32::MAX,
    ];
    let mut worst = 0;
    for (width, height) in [
        (small, small),
        (big, big),
        (big, small),
        (small, big),
        (1e30, 1e30),
        (1600.0, 900.0),
    ] {
        let world = World::new(width, height).unwrap();
        let mut rng = Rng::new(3);
        let mut positions: Vec<Vec2> = (0..20_000)
            .map(|_| Vec2::new(rng.next_f32() * width, rng.next_f32() * height))
            .collect();
        positions.extend([
            Vec2::new(f32::NAN, f32::INFINITY),
            Vec2::new(f32::NEG_INFINITY, -1e30),
            Vec2::new(f32::MAX, -f32::MAX),
        ]);
        for radius in radii {
            let mut grid = SpatialGrid::new();
            let (_, largest) = counted(|| grid.prepare(&world, &positions, radius));
            let (nx, ny) = grid.cells();
            assert!(
                largest <= 8 << 20,
                "{width} x {height}, radius {radius}: one allocation of {largest} bytes, \
                 cells {nx} x {ny}"
            );
            worst = worst.max(largest);
        }
    }
    // Some call did build a grid, so the bound was exercised.
    assert!(worst >= 20_000 * 4, "largest allocation was {worst} bytes");
}
