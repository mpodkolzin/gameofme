//! Golden-state regression test: the exact state each existing rule file reaches, frozen as
//! one 64-bit fingerprint per entry.
//!
//! **What it guards.** A change to the core (`crates/sim`) must leave the state produced by
//! the existing rule files bit-identical, unless the change is meant to alter it. The other
//! tests cannot see such a change: they compare the grid against all-pairs and one run against
//! another of the same build, so a change that moves both sides the same way passes them. Here
//! every library entry in `rules/`, and the app's random-rules mode, is stepped from a fixed
//! seed and its final positions, velocities and colours are hashed and compared with a
//! constant in [`GOLDEN`]. The energies are hashed after them; a rule set without energy
//! rules has none, so its fingerprint is the one it had before energy existed.
//!
//! **What a mismatch means.** The project's determinism guarantee is "same build and machine"
//! only: the damping in a step uses `exp`, which comes from the platform's maths library, and
//! its last bit may differ between platforms and toolchains. So:
//!
//! - some entries mismatch, or all do right after a change to `crates/sim` or `rules/`: the
//!   change altered the simulation's state. That is a bug unless it was the intent.
//! - every entry mismatches at once on another machine, operating system or toolchain, with
//!   no change to `crates/sim` or `rules/`: it may be the platform and not a bug. Check by
//!   running the test at the unchanged commit on that machine.
//!
//! The table was generated on macOS on arm64 with rustc 1.100.0; debug and release builds
//! gave the same values there.
//!
//! **Regenerating the table, deliberately.** Only when a change is meant to alter the state
//! (and then say so in the change). Run
//!
//! ```text
//! cargo test -p gameofme-runner --test golden_state
//! ```
//!
//! The failure message prints one line per mismatching entry in the form of a table row;
//! paste those lines over the rows of the same name in [`GOLDEN`], then run the test again in
//! debug and with `--release` and check both pass. Changing [`SEED`], [`PARTICLES`],
//! [`WORLD`], [`DT`] or [`STEPS`] changes every row.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use gameofme_rules::load;
use gameofme_sim::{EnergySet, Params, Particles, Rng, RuleSet, SimError, Simulation, Vec2, World};

/// The seed of every run.
const SEED: u64 = 7;

/// The particle count: with [`WORLD`], the density of the app's default setup (1,000
/// particles in 1600x900), the same reduction the runner's quick command uses.
const PARTICLES: usize = 300;

/// World width and height.
const WORLD: (f32, f32) = (876.0, 493.0);

/// The timestep, the default of the app and of the runner.
const DT: f32 = 1.0 / 60.0;

/// Steps before the state is hashed: 200 is 3.3 simulated seconds, enough for particles to
/// interact and to cross the world's edge (measured when the table was first generated, for
/// the ten rows it then had, the nine static entries and the random-rules mode: each had
/// between 16 and 197 edge crossings, and a mean path of 25 to 347 units per particle; the
/// `cycle` and `chain` rows were added later, were not measured this way, and also exercise
/// conversion and, for `chain`, energy and starvation).
/// More
/// steps add run time to every `cargo test` and little coverage: a changed step shows in the
/// bits from the first one.
const STEPS: u64 = 200;

/// The colour count of the app's random-rules mode (`SimConfig::default().colours`).
const RANDOM_COLOURS: usize = 6;

/// The name of the row for the app's random-rules mode, which has no file.
const RANDOM: &str = "(random rules)";

/// The frozen fingerprints: one row per library entry, named after its file in `rules/`, and
/// one for the random-rules mode. See the header for when and how to regenerate.
#[rustfmt::skip]
const GOLDEN: &[(&str, u64)] = &[
    ("frost",          0xea06_c4f9_a4c7_7040),
    ("droplets",       0x4847_7c0b_a940_0f68),
    ("continents",     0x2be3_628a_ee69_917b),
    ("archipelago",    0xa7ab_878e_590f_7431),
    ("hot-gas",        0x560e_59ea_f3ff_303a),
    ("chasers",        0xe88d_67d5_6b0c_56b9),
    ("herds",          0x5c58_1a35_0bd5_60a9),
    ("drifters",       0xf1e3_df6d_0e3c_4e30),
    ("boil",           0xd7ef_fe78_2842_0d80),
    // A dynamic entry: its run converts, so this row also pins the conversion step and its
    // random draw, which the rows of the static entries do not reach.
    ("cycle",          0x3664_361b_2405_0ff9),
    // A dynamic entry with energy: this row also pins the energy passes of the step (credit,
    // drain and starvation) and the staggered start, and its fingerprint covers the energies.
    ("chain",          0xb99b_fef9_1d91_686f),
    (RANDOM,           0x8635_ca93_8855_7a68),
];

/// 64-bit FNV-1a, written out here so the fingerprint depends on nothing but this file.
struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    fn new() -> Fnv1a {
        Fnv1a(Self::OFFSET_BASIS)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    /// Feeds both components of every vector, x then y, as the little-endian bytes of their
    /// bit patterns. Bit patterns and not values, so `0.0` and `-0.0` differ.
    fn write_vectors(&mut self, vectors: &[Vec2]) {
        for v in vectors {
            self.write(&v.x.to_bits().to_le_bytes());
            self.write(&v.y.to_bits().to_le_bytes());
        }
    }
}

/// The fingerprint of a state: every position, then every velocity, then every colour, then
/// every energy as the little-endian bytes of its bit pattern, each in index order.
///
/// Without energy rules the energy array is empty and feeds nothing, so the value is the
/// hash of the first three alone: the rows recorded before energy existed still hold.
fn fingerprint(particles: &Particles) -> u64 {
    let mut hash = Fnv1a::new();
    hash.write_vectors(particles.positions());
    hash.write_vectors(particles.velocities());
    hash.write(particles.colours());
    for energy in particles.energy() {
        hash.write(&energy.to_bits().to_le_bytes());
    }
    hash.0
}

fn world() -> World {
    World::new(WORLD.0, WORLD.1).expect("the world size is valid")
}

fn rule_file(slug: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../rules")
        .join(format!("{slug}.toml"))
}

/// A library entry as the runner and `--rules` build it: the seed only places the particles.
fn library_simulation(slug: &str) -> Simulation {
    let path = rule_file(slug);
    let file = load(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    Simulation::from_seed(world(), file.rules, PARTICLES, DT, SEED)
        .unwrap_or_else(|error| panic!("{slug}: {error}"))
}

/// The app's random-rules mode, in the order `build_simulation` in `crates/app` uses: one
/// generator from the seed draws the rules first and then the spawn.
fn random_rules_simulation() -> Result<Simulation, SimError> {
    let world = world();
    let mut rng = Rng::new(SEED);
    let rules = RuleSet::random(RANDOM_COLOURS, Params::default(), &mut rng)?;
    let particles = Particles::spawn_uniform(&world, PARTICLES, RANDOM_COLOURS, &mut rng)?;
    Simulation::new(world, rules, particles, DT)
}

/// The rows whose rule file has an `[energy]` table. Every other row, the random-rules mode
/// included, must run without energy: see [`Run::has_energy_rules`].
const WITH_ENERGY: &[&str] = &["chain"];

/// The fingerprints of one row's run: of the spawn, of the state one step before [`STEPS`],
/// and of the state after [`STEPS`] steps, which is the one the table holds. With them, what
/// the run says about energy after its last step.
struct Run {
    spawn: u64,
    one_step_short: u64,
    end: u64,
    /// Whether the rule set has energy rules (`rules().energy()`).
    has_energy_rules: bool,
    /// `Simulation::starved()` after the last step.
    starved: u64,
    /// The length of `particles().energy()` after the last step.
    energies: usize,
}

fn run(name: &str) -> Run {
    let mut sim = if name == RANDOM {
        random_rules_simulation().unwrap_or_else(|error| panic!("{name}: {error}"))
    } else {
        library_simulation(name)
    };
    assert_eq!(sim.particles().len(), PARTICLES, "{name}");
    let spawn = fingerprint(sim.particles());
    for _ in 0..STEPS - 1 {
        sim.step();
    }
    let one_step_short = fingerprint(sim.particles());
    sim.step();
    assert_eq!(sim.step_count(), STEPS, "{name}");
    Run {
        spawn,
        one_step_short,
        end: fingerprint(sim.particles()),
        has_energy_rules: sim.rules().energy().is_some(),
        starved: sim.starved(),
        energies: sim.particles().energy().len(),
    }
}

/// A fingerprint as it is written in [`GOLDEN`].
fn literal(value: u64) -> String {
    let hex = format!("{value:016x}");
    format!(
        "0x{}_{}_{}_{}",
        &hex[0..4],
        &hex[4..8],
        &hex[8..12],
        &hex[12..16]
    )
}

/// A row as it is written in [`GOLDEN`], aligned like the table.
fn row(name: &str, value: u64) -> String {
    format!("    {:<18} {}),", format!("(\"{name}\","), literal(value))
}

/// The test of this file. It reports every mismatching row, not only the first.
///
/// Before comparing, it checks that the fingerprint is sensitive to the stepping, or the
/// table would guard nothing: for every row the spawn and the state one step short of
/// [`STEPS`] give other values than the final state. It also checks, row by row, that a rule
/// set without energy rules ends with no energy array and no starvation, and that a row of
/// [`WITH_ENERGY`] ends with one energy per particle and at least one starvation.
#[test]
fn every_rule_file_reaches_its_golden_state() {
    let mut mismatches = String::new();
    let mut count = 0;
    for &(name, expected) in GOLDEN {
        let run = run(name);
        assert_ne!(run.end, run.spawn, "{name}: the run did not move the spawn");
        assert_ne!(
            run.end, run.one_step_short,
            "{name}: the last step changed nothing"
        );
        // Energy is where the rule file says it is and nowhere else: a rule set without an
        // `[energy]` table has no energy array and never starves a particle, which is why
        // its row is the one recorded before energy existed.
        assert_eq!(
            run.has_energy_rules,
            WITH_ENERGY.contains(&name),
            "{name}: WITH_ENERGY must list exactly the rows whose rules have an energy table"
        );
        if run.has_energy_rules {
            assert_eq!(run.energies, PARTICLES, "{name}: one energy per particle");
            assert!(run.starved > 0, "{name}: nothing starved in {STEPS} steps");
        } else {
            assert_eq!(run.energies, 0, "{name}: energies without an energy table");
            assert_eq!(
                run.starved, 0,
                "{name}: starvations without an energy table"
            );
        }
        if run.end != expected {
            count += 1;
            writeln!(
                mismatches,
                "{}   // expected {}",
                row(name, run.end),
                literal(expected)
            )
            .unwrap();
        }
    }
    assert!(
        count == 0,
        "\n{count} of {} golden states differ after {STEPS} steps (seed {SEED}, {PARTICLES} \
         particles, {}x{} world).\n\
         Each line below is the row the table would need, with the actual value, followed by \
         the value the table expects:\n\n{mismatches}\n\
         If crates/sim or rules/ changed, the change altered the simulation's state; that is a \
         bug unless it was the intent. If every row differs on an unchanged tree, it may be \
         the platform's `exp`. See the header of {} before pasting anything.\n",
        GOLDEN.len(),
        WORLD.0,
        WORLD.1,
        file!(),
    );
}

/// The table names each library entry once, and each row has its own value: two rows with
/// one value would mean two entries were built from the same rules.
#[test]
fn the_table_has_one_distinct_row_per_entry() {
    assert_eq!(
        GOLDEN.len(),
        12,
        "eleven library entries and the random mode"
    );
    for (index, &(name, value)) in GOLDEN.iter().enumerate() {
        for &(other, other_value) in &GOLDEN[..index] {
            assert_ne!(name, other, "a name is listed twice");
            assert_ne!(value, other_value, "{name} and {other} share a value");
        }
        if name != RANDOM {
            assert!(rule_file(name).is_file(), "no rules/{name}.toml");
        }
    }
    for name in WITH_ENERGY {
        assert!(
            GOLDEN.iter().any(|(row, _)| row == name),
            "{name} is in WITH_ENERGY and has no row"
        );
    }
}

/// The published test vectors of 64-bit FNV-1a.
#[test]
fn the_hash_is_fnv_1a() {
    let hash = |bytes: &[u8]| {
        let mut hash = Fnv1a::new();
        hash.write(bytes);
        hash.0
    };
    assert_eq!(hash(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(hash(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(hash(b"foobar"), 0x8594_4171_f739_67e8);
}

/// The fingerprint covers positions, velocities and colours, in that order, and tells `-0.0`
/// from `0.0`.
#[test]
fn the_fingerprint_covers_every_field() {
    let state = |positions: Vec<Vec2>, velocities: Vec<Vec2>, colours: Vec<u8>| {
        fingerprint(&Particles::new(positions, velocities, colours).unwrap())
    };
    let p = || vec![Vec2::new(1.0, 2.0), Vec2::new(3.0, 4.0)];
    let v = || vec![Vec2::new(5.0, 6.0), Vec2::new(0.0, 8.0)];
    let base = state(p(), v(), vec![0, 1]);

    assert_eq!(base, state(p(), v(), vec![0, 1]));
    let mut moved = p();
    moved[1].y = 4.5;
    assert_ne!(base, state(moved, v(), vec![0, 1]), "a position");
    let mut faster = v();
    faster[0].x = 5.5;
    assert_ne!(base, state(p(), faster, vec![0, 1]), "a velocity");
    let mut negative_zero = v();
    negative_zero[1].x = -0.0;
    assert_ne!(
        base,
        state(p(), negative_zero, vec![0, 1]),
        "the sign of zero"
    );
    assert_ne!(base, state(p(), v(), vec![1, 1]), "a colour");
    assert_ne!(
        base,
        state(v(), p(), vec![0, 1]),
        "positions and velocities swapped"
    );
}

/// The fingerprint covers the energies, and an empty energy array adds nothing to it.
///
/// Two colours without forces, three particles at rest far apart, zero steps: with and
/// without energy rules the positions, velocities and colours are the same, so only the
/// energies can tell the fingerprints apart.
#[test]
fn the_fingerprint_covers_the_energies_and_an_empty_array_adds_nothing() {
    let plain = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
    let with_energy = |initial: Vec<f32>| {
        let table = EnergySet::new(initial, vec![1.0, 0.0], vec![1, 1]).unwrap();
        plain.with_energy(Some(table)).unwrap()
    };
    let state = |rules: RuleSet| {
        let positions = vec![
            Vec2::new(100.0, 100.0),
            Vec2::new(400.0, 100.0),
            Vec2::new(700.0, 100.0),
        ];
        let particles = Particles::new(positions, vec![Vec2::ZERO; 3], vec![0, 1, 0]).unwrap();
        Simulation::new(world(), rules, particles, DT).unwrap()
    };

    // Without energy rules: no energies, and the value is the hash of the three arrays as
    // it was computed before the energies were added.
    let bare = state(plain.clone());
    assert!(bare.particles().energy().is_empty());
    let mut before = Fnv1a::new();
    before.write_vectors(bare.particles().positions());
    before.write_vectors(bare.particles().velocities());
    before.write(bare.particles().colours());
    assert_eq!(fingerprint(bare.particles()), before.0);

    let three = state(with_energy(vec![3.0, 0.0]));
    assert_eq!(three.particles().energy().len(), 3);
    assert_eq!(three.particles().colours(), bare.particles().colours());
    assert_ne!(
        fingerprint(three.particles()),
        fingerprint(bare.particles()),
        "energies present"
    );
    assert_eq!(
        fingerprint(three.particles()),
        fingerprint(state(with_energy(vec![3.0, 0.0])).particles())
    );
    let five = state(with_energy(vec![5.0, 0.0]));
    assert_ne!(
        fingerprint(three.particles()),
        fingerprint(five.particles()),
        "an energy value"
    );
}
