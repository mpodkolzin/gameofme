# Milestone 4 design: rule files, headless runner and metrics

Written by the architect on 2026-12-11. Tasks 1 to 3 need no decision. Tasks 4 to 7 wait on
the user's answer to open decision 1 (third-party dependencies).

Three things here were checked by running code, and the rest is reasoned from reading the
source:

- **Matrix orientation:** the architect read the reference's force loop; it matches ours
  (section 1.2).
- **Cluster defaults:** measured with a scratch prototype outside the repository (section 1.5).
- **`toml` and `serde_json` behaviour:** the versions in `Cargo.lock` were run against
  malformed input (section 1.3).

The example rule file and the "still" fixture describe behaviour predicted from the force
model; nobody has run them.

## 0. Summary

- **Rule file:** TOML, holding a name, a description, the matrix and all six parameters. World
  size, particle count, timestep, steps and seeds are run settings, not part of the file.
- **Crates:** the core stays dependency-free. Two new crates carry the dependencies:
  - `crates/rules` (`gameofme-rules`): parser, writer, loader. Uses `serde` and `toml`.
  - `crates/runner` (`gameofme-runner`, binary `gameofme-run`): a library function `run()`
    plus a thin command line. Uses `serde` and `serde_json`.
- **Core changes:** detailed `SimError` payloads, stricter `World::new` and `dt`, fallible
  spawning, `Simulation::from_seed`, and a new `metrics` module.
- **Metrics:** mean speed, mean kinetic energy per particle, and four cluster figures plus a
  size histogram. Clusters are connected components over all colours, linked below
  `0.75 * r_repel`, counted from 10 particles up.
- **Output:** one JSON document on stdout, byte-identical for the same build, machine and
  arguments, whatever the thread count.
- **App:** `--rules PATH` alongside the seed. Without it the app builds exactly what it builds
  today, so the default picture does not change.

## 1. The design

### 1.1 Crate layout

| Crate | Path | Depends on | Holds |
|---|---|---|---|
| `gameofme-sim` | `crates/sim` | nothing | rule values, step, spawning, metrics |
| `gameofme-rules` | `crates/rules` (new) | sim, `serde`, `toml` | rule file parse, write, load |
| `gameofme-runner` | `crates/runner` (new) | sim, rules, `serde`, `serde_json` | `run()`, report, CLI |
| `gameofme` | `crates/app` | sim, rules, `bevy` | `--rules` flag |

The rule library directory is `rules/` at the repository root. This milestone adds
`rules/sample.toml` and `rules/README.md` (the format reference); milestone 5 fills the
directory.

### 1.2 The rule file

```toml
# gameofme rule file. Format reference: rules/README.md
format = 1
name = "sample"
description = """
Format sample: three colours, each drawn to the next and pushed away by the previous.
Not a library entry; its behaviour has not been characterised.
"""

# matrix[subject][other]: the force on a particle of colour `subject` (the row)
# from a neighbour of colour `other` (the column). Positive attracts. Range [-1, 1].
# The number of rows is the number of colours; every row has that many entries.
matrix = [
    [ 0.4,  0.7, -0.5],
    [-0.5,  0.4,  0.7],
    [ 0.7, -0.5,  0.4],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0
```

Rules of the format:

- **`format`** is required and must be `1`. It changes only for an incompatible change; adding
  an optional table does not change it.
- **`name`** is required. **`description`** is optional and defaults to empty.
- **`matrix`** is an array of rows. Row = subject, column = other, both 0-based. This is the
  same order as `RuleSet::new`'s row-major vector (`crates/sim/src/rules.rs:80`, `:131-138`).
- **There is no `colours` key.** The colour count is the row count, so there is one fewer
  thing to get inconsistent when code adds or removes a colour.
- **All six `[params]` keys are required.** A rule file is a complete value with no hidden
  defaults; if `Params::default()` ever changes, existing files keep their meaning.
- **Unknown keys are errors**, so a typo such as `frictoin` is reported instead of ignored.
- Integers are accepted where a number is expected (`1` for `1.0`). TOML's `nan` and `inf`
  parse and are then rejected by validation.

**Matrix orientation against the reference.** The architect read the reference's model and
force loop on its `main` branch. Its `weight(source, target)` indexes `source * N + target`,
and the loop calls it with the particle being moved first and the neighbour second. Its matrix
UI lays out rows as the first argument. So its rows are the moved particle, the same as our
`weight(subject, other)`. The open decision "may read transposed" can be closed: they do not.
Nothing was copied.

**What is deliberately not in the file:** world size, particle count, `dt`, steps, seeds.
Reasons:

- The same rule set is scored under several settings (small and fast for search, full size for
  a final check), and the app owns its own world size.
- Every run's JSON echoes its settings, so recorded metrics always carry the conditions they
  were measured under.
- An optional `[run]` table of suggested settings can be added later without a format change
  (open decision 3).

**Room for later milestones:**

- Milestone 7 (dynamic rules): a new optional table such as `[dynamics]`, parsed into a new
  field next to `rules`.
- Milestone 9 (evolution): mutation and crossover work on `RuleSet` values through
  `colours()`, `matrix()`, `params()` and `RuleSet::new`, then `to_toml` writes the survivors.
  No mutation helper is added now.

### 1.3 Loader API (`crates/rules/src/lib.rs`)

```rust
pub const FORMAT_VERSION: u32 = 1;
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct RuleFile {
    pub name: String,
    pub description: String,
    pub rules: gameofme_sim::RuleSet,
}

pub fn parse(text: &str) -> Result<RuleFile, RuleFileError>;
pub fn load(path: &Path) -> Result<RuleFile, RuleFileError>;
pub fn to_toml(file: &RuleFile) -> String;

#[derive(Debug)]
pub enum RuleFileError {
    Io { path: PathBuf, source: std::io::Error },
    TooLarge { path: PathBuf, bytes: u64 },
    Syntax(String),                       // the toml crate's message, with line and column
    UnsupportedFormat { found: u32 },
    MatrixNotSquare { row: usize, len: usize, colours: usize },
    Invalid(gameofme_sim::SimError),
}
```

How `parse` works:

1. Deserialize a one-field probe (`format` only, unknown keys allowed) and check the version.
   This makes a future-format file report "unsupported format 2", not "unknown field".
2. Deserialize the private `Raw` structs with `#[serde(deny_unknown_fields)]`.
3. Check every row has `matrix.len()` entries, flatten, and call `RuleSet::new`.

Validation rules live only in the core. The loader checks shape (square matrix, version) and
nothing else, so the two cannot drift.

How errors name the bad value:

- **Syntax, wrong type, unknown key, missing key, duplicate key:** line, column and a source
  snippet, from the `toml` crate. `toml` 1.2.3 prints, for example,
  `TOML parse error at line 6, column 1 ... unknown field 'frictoin', expected ...`.
- **Bad values:** the field path from the core's error, for example
  `matrix row 2, column 4 is 1.5; weights must be in [-1, 1]` or `parameter friction is NaN`.
- The command line prefixes the file path.

`to_toml` writes the layout shown in 1.2 by hand (one matrix row per line), with floats
printed by `{:?}` (shortest text that round-trips an `f32`; valid TOML, checked for `1e-7` and
`3.4028235e38`). Strings are escaped through `toml::Value::String`. It is in this milestone
because round-trip tests need it and milestones 6 and 9 save files.

### 1.4 Core changes (`crates/sim`)

**Detailed errors (`error.rs`).** Carried-over bullet 1.

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum SimError {
    InvalidWorld { field: &'static str, value: f32 },          // "width" or "height"
    InvalidParam { field: &'static str, value: f32 },          // one of the six names
    UnorderedRadii { r_repel: f32, r_peak: f32, r_attract: f32 },
    InvalidColourCount { colours: usize },
    InvalidMatrixLength { colours: usize, len: usize },
    InvalidWeight { subject: usize, other: usize, value: f32 },
    InvalidParticles,                                          // unchanged
    ColourOutOfRange,                                          // unchanged
    InvalidTimestep { value: f32 },
    TooManyParticles { count: usize },                         // new
}
```

- The first failure is reported, in a fixed order: `width` before `height`; the six parameters
  in declaration order, then the radii ordering; in `RuleSet::new` the colour count, the
  length, the first bad weight in row-major order, then the parameters (the order already at
  `rules.rs:81-91`).
- A payload can be NaN, and NaN is not equal to itself, so `assert_eq!` on such an error
  fails. Tests use `matches!(err, SimError::InvalidParam { field: "friction", .. })`.
- This breaks about 56 assertions that compare against the old unit variants, in `rules.rs`,
  `world.rs`, `sim.rs`, `particles.rs`, `error.rs` and `tests/verifier_findings.rs`. The
  rewrite is mechanical.
- `InvalidParticles` and `ColourOutOfRange` stay as they are; no loader path produces them.

**Subnormal sizes and timestep.** Carried-over bullet 4.

- `World::new` (`world.rs:16`) requires
  `size.is_normal() && size > 0.0 && size <= f32::MAX / 4.0`.
- The timestep check (`sim.rs:50`) requires `dt.is_normal() && dt > 0.0`.
- No existing test passes a subnormal world size or timestep (the `1e-45` values in the test
  files are radii and positions), and no state for any seed changes.

**Fallible spawning.** Carried-over bullet 3.

- `Particles::spawn_uniform` (`particles.rs:52-56`) reserves its three arrays with
  `try_reserve_exact` and returns `TooManyParticles { count }` on failure, still drawing
  nothing from the generator.
- This fixes the capacity-overflow panic and an allocator refusal. It does not protect against
  an operating system that grants the memory lazily, so the runner also caps the count
  (section 1.6).

**One way to build from a seed (`sim.rs`).** Carried-over bullet 2.

```rust
impl Simulation<SpatialGrid> {
    /// Spawns `count` particles from `Rng::new(seed)` and builds the simulation.
    /// The timestep is checked before anything is allocated.
    pub fn from_seed(world: World, rules: RuleSet, count: usize, dt: f32, seed: u64)
        -> Result<Self, SimError>;
}
```

- The runner and the app both call this, so a file, a seed and the same settings give the same
  initial state in both.
- With rules from a file, nothing but spawning draws from the generator, so the stream-sharing
  problem cannot arise.
- The app and the benchmark already draw rules before spawning
  (`crates/app/src/simulation.rs:43-44`, `crates/sim/benches/step.rs:75-77`). The remaining
  example of the wrong order is the crate's doc example (`lib.rs:18-19`), which is swapped.
  Test files keep their order; it affects no user.

**`Simulation::search()` accessor (milestone 3 leftover).** Still not added. Metrics need a
grid prepared with the link radius, not `r_attract`, so they build their own.

### 1.5 Metrics (`crates/sim/src/metrics.rs`, new)

They live in the core because they need no dependency, the app may show them, and milestone 8
needs the simulation to measure itself.

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetricsConfig {
    pub link_radius: f32,
    pub min_cluster_size: usize,
}
impl MetricsConfig {
    /// link_radius = 0.75 * r_repel, min_cluster_size = 10.
    pub fn for_params(params: &Params) -> MetricsConfig;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub particles: usize,
    pub mean_speed: f64,
    pub mean_kinetic_energy: f64,
    pub cluster_count: usize,
    pub largest_cluster_fraction: f64,
    pub clustered_fraction: f64,
    pub mean_cluster_size: f64,
    /// Every component, singletons included, largest first.
    pub component_sizes: Vec<u32>,
}

pub fn measure<N: NeighbourSearch>(sim: &Simulation<N>, config: &MetricsConfig) -> Metrics;

/// Bin k counts the components whose size is in [2^k, 2^(k+1)).
/// Length is 0 for no particles, otherwise ilog2(particles) + 1.
pub fn size_histogram(component_sizes: &[u32], particles: usize) -> Vec<u32>;
```

Definitions, with `n` the particle count (every value is 0 when `n` is 0, and no value is ever
NaN):

| Metric | Definition |
|---|---|
| `mean_speed` | mean of `sqrt(vx² + vy²)`, computed in `f64`, summed in index order |
| `mean_kinetic_energy` | mean of `0.5 * (vx² + vy²)`, unit mass, per particle |
| component | a connected set under "toroidal distance below `link_radius`", all colours together |
| cluster | a component with at least `min_cluster_size` particles |
| `cluster_count` | number of clusters |
| `largest_cluster_fraction` | size of the largest component over `n` |
| `clustered_fraction` | particles in clusters over `n` |
| `mean_cluster_size` | mean size of the clusters; 0 when there are none |

Algorithm:

- Prepare a local `SpatialGrid` with the link radius and the simulation's positions; for each
  `i`, for each candidate `j > i`, link when `dx² + dy² < link²`, computed in `f64` from
  `World::delta`.
- Taking a `&Simulation` guarantees the positions are inside the world, which the grid's
  contract requires (`neighbours.rs:16-17`).
- Union-find over `u32` parents; then count sizes and sort descending.
- A link radius that is not greater than zero (including NaN) links nothing. An infinite
  radius links everything and costs an all-pairs pass.
- Only `+ - * /` and `sqrt` are used. No `hypot`, `powf` or `log2`: those come from the
  platform maths library and would add to the one non-portable call the core has today.
  Histogram bins use integer `ilog2`.

Order independence: the component sizes, and everything derived from them, are integers and
exactly independent of particle order. The two velocity means depend on summation order in the
last bits; the spawn fixes the order, so they are reproducible.

**Why all colours together.** The structures of interest are multi-colour (a core of one
colour with a shell of another). Per-colour clustering would split them. Per-colour figures
can be added later as new fields.

**Why `0.75 * r_repel` and 10.** Measured with a scratch prototype: 1,000 particles, 1600x900,
random rule sets, seeds 1 to 4, comparing the uniform spawn (which has no structure) with the
state after 2,000 steps.

| Link radius, minimum size | Spawn: clusters, clustered fraction | After 2,000 steps: clusters, clustered fraction |
|---|---|---|
| 50 (`r_peak`), 5 | 2 to 4, 0.98 to 0.99 (one giant component) | 15 to 25, 0.84 to 0.93 |
| 25 (`r_repel`), 5 | 35 to 48, 0.23 to 0.32 | 16 to 25, 0.69 to 0.80 |
| 25 (`r_repel`), 10 | 3 to 5, 0.03 to 0.06 | 7 to 17, 0.65 to 0.79 |
| 18.75, 10 | 0, 0.00 | 5 to 16, 0.59 to 0.74 |

- At `r_peak` the unstructured spawn already forms one component, so the metric says nothing.
- At `r_repel` with a minimum of 5 the spawn shows more clusters than the evolved state.
- At `0.75 * r_repel` with a minimum of 10 the spawn reads as zero on all four seeds while the
  evolved state keeps most of its clustered particles.
- This is four rule sets at one density. A uniform gas starts forming chance clusters as
  `π * link² * n / area` approaches about 4.5 (the 2D percolation point); the defaults give
  0.77 at the app's density. At much higher densities the defaults will need overriding, which
  the runner allows.
- With `r_repel = 0` the default link radius is 0 and nothing clusters; the flag overrides it.

**Measured again with the real `measure` (task 3), seeds 1 to 16.** Same setup. Seeds 1 to 4
reproduce the prototype's table exactly. Ranges across the 16 seeds:

| Link radius, min size | Spawn: clusters | Spawn: clustered | 2,000 steps: clusters | 2,000 steps: clustered |
|---|---|---|---|---|
| 50, 5 | 1 to 5 | 0.98 to 0.99 | 15 to 29 | 0.81 to 0.98 |
| 25, 5 | 32 to 48 | 0.22 to 0.32 | 11 to 39 | 0.52 to 0.95 |
| 25, 10 | 2 to 8 | 0.02 to 0.10 | 7 to 28 | 0.46 to 0.91 |
| 18.75, 10 (default) | 0 to 1 | 0.00 to 0.011 | 5 to 25 | 0.41 to 0.86 |

The data supports the defaults: it is the only row where the spawn reads as empty and the
evolved state stays clearly apart (lowest evolved clustered fraction 0.41, highest spawn
0.011). Two corrections to the wording above:

- "Zero on the spawn" is not strict. Seed 12 has one chance cluster of 11 particles. A test
  asserting `clustered_fraction` below 0.05 on the spawn holds; one asserting
  `cluster_count == 0` would fail.
- The evolved range is wider than four seeds showed: clustered fraction 0.41 to 0.86, not 0.59
  to 0.74.

One `measure` call at 1,000 particles takes 0.16 to 0.18 ms on the spawn and 0.41 to 2.0 ms
after 2,000 steps, depending on how dense the clusters are.

Behaviours the design left open, chosen in task 3: `measure` panics above `u32::MAX`
particles; a `min_cluster_size` of 0 counts every component as a cluster; `size_histogram`
skips a size of 0 or one too large for the particle count.

### 1.6 The runner (`crates/runner`)

**Library (`src/lib.rs`).** Evolution in milestone 9 calls this in-process, with no file and
no child process.

```rust
pub const MAX_PARTICLES: usize = 1_000_000;
pub const MAX_SEEDS: usize = 1_000;
pub const MAX_SAMPLES: u64 = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct RunSettings {
    pub world: (f32, f32),        // default 1600 x 900
    pub particles: usize,         // default 1000
    pub dt: f32,                  // 1.0 / 60.0; no flag yet
    pub steps: u64,               // default 2000
    pub burn_in: u64,             // default 1000
    pub sample_every: u64,        // default 100
    pub seeds: Vec<u64>,          // default 1..=5
    pub metrics: MetricsConfig,   // default MetricsConfig::for_params
    pub jobs: usize,              // default min(seeds, available cores)
}
impl RunSettings {
    pub fn defaults_for(rules: &RuleSet) -> RunSettings;
    pub fn validate(&self) -> Result<(), RunError>;
}

pub fn run(rules: &RuleSet, settings: &RunSettings) -> Result<Report, RunError>;
impl Report { pub fn to_json(&self, name: &str, pretty: bool) -> String; }
```

**Sampling.** A sample is taken after step `s` for every `s` in `burn_in..=steps` where
`(steps - s) % sample_every == 0`. The final state is always sampled. With the defaults that
is 11 samples (steps 1000, 1100, ..., 2000). `--steps 0` samples the spawn only, which gives
the no-structure baseline for the chosen settings.

**Aggregation.** All standard deviations are population deviations (divide by the count),
computed in two passes (mean, then squared differences), so one sample or one seed gives 0.

- Per seed, per metric: `mean`, `std`, `min`, `max` over the samples, and `last` (the final
  state). `std` over time is what separates a steady state from an oscillating one.
- Across seeds, per metric: `mean`, `std`, `min`, `max` of the per-seed means. A small `std`
  here is what "stable across seeds" means in milestone 5.
- Histogram: mean count per bin over samples, then the mean of those over seeds.

**Threads.** Seeds run on `std::thread::scope` workers that take the next seed index from an
atomic counter and write into that seed's slot. Each seed's simulation is independent, so the
result does not depend on `jobs`, and `jobs` is not echoed in the output.

**Command line (`src/cli.rs`, `src/main.rs`).** Hand-parsed; ten flags do not justify a parser
dependency.

```text
gameofme-run <RULE_FILE> [options]

  --seeds LIST        numbers and inclusive ranges, comma-separated: 1-5 or 3,7,42   [1-5]
  --steps N           total steps per seed                                           [2000]
  --burn-in N         steps before the first sample                                  [1000]
  --sample-every N    steps between samples, counted back from the last step         [100]
  --particles N       at most 1000000                                                [1000]
  --world WxH         world size, for example 1600x900                               [1600x900]
  --link-radius R     cluster link distance                                          [0.75 * r_repel]
  --min-cluster N     smallest component counted as a cluster                        [10]
  --jobs N            worker threads                                                 [min(seeds, cores)]
  --pretty            indent the JSON
  --help
```

- Both `--flag value` and `--flag=value` are accepted. Exactly one positional argument. A
  repeated flag, an unknown flag or a duplicate seed is an error.
- **stdout:** exactly one JSON document and a newline, compact unless `--pretty`. `--help`
  prints usage to stdout.
- **stderr:** nothing on success. On failure one line, `error: <what>`, naming the flag or the
  file and the bad value.
- **Exit codes:** 0 success; 1 the rule file could not be read, parsed or validated, or the
  run could not be built; 2 bad command line.
- No wall-clock time appears anywhere in the output.

**JSON schema.** Key order is fixed by struct declaration order. Consumers must ignore keys
they do not know; `schema` changes only when a key is removed or changes meaning. The numbers
below are invented to show the shape; `runs` has one entry of this shape per seed.

```json
{
  "schema": 1,
  "rules": { "name": "sample", "colours": 3 },
  "settings": {
    "world": [876.0, 493.0],
    "particles": 300,
    "dt": 0.016666668,
    "steps": 500,
    "burn_in": 300,
    "sample_every": 100,
    "samples": 3,
    "link_radius": 18.75,
    "min_cluster_size": 10,
    "seeds": [1, 2]
  },
  "summary": {
    "mean_speed": { "mean": 40.0, "std": 1.5, "min": 38.5, "max": 41.5 },
    "mean_kinetic_energy": { "mean": 1010.0, "std": 60.0, "min": 950.0, "max": 1070.0 },
    "cluster_count": { "mean": 6.5, "std": 0.5, "min": 6.0, "max": 7.0 },
    "largest_cluster_fraction": { "mean": 0.2, "std": 0.02, "min": 0.18, "max": 0.22 },
    "clustered_fraction": { "mean": 0.6, "std": 0.03, "min": 0.57, "max": 0.63 },
    "mean_cluster_size": { "mean": 27.9, "std": 0.6, "min": 27.3, "max": 28.5 },
    "cluster_size_histogram": {
      "bin_min": [1, 2, 4, 8, 16, 32, 64, 128, 256],
      "mean_count": [70.0, 12.5, 5.0, 3.0, 2.5, 1.5, 0.5, 0.0, 0.0]
    }
  },
  "runs": [
    {
      "seed": 1,
      "metrics": {
        "mean_speed": { "mean": 41.5, "std": 1.2, "min": 40.1, "max": 43.0, "last": 40.1 },
        "mean_kinetic_energy": { "mean": 1070.0, "std": 55.0, "min": 995.0, "max": 1125.0, "last": 995.0 },
        "cluster_count": { "mean": 7.0, "std": 0.8, "min": 6.0, "max": 8.0, "last": 7.0 },
        "largest_cluster_fraction": { "mean": 0.22, "std": 0.01, "min": 0.21, "max": 0.23, "last": 0.23 },
        "clustered_fraction": { "mean": 0.63, "std": 0.02, "min": 0.6, "max": 0.65, "last": 0.65 },
        "mean_cluster_size": { "mean": 27.3, "std": 2.1, "min": 24.4, "max": 30.0, "last": 27.9 }
      },
      "cluster_size_histogram": {
        "bin_min": [1, 2, 4, 8, 16, 32, 64, 128, 256],
        "mean_count": [66.0, 12.0, 5.0, 3.0, 3.0, 1.0, 1.0, 0.0, 0.0]
      }
    }
  ]
}
```

**Performance expectation.**

- Milestone 3 measured 1.09 ms per step at 1,000 particles, 4.70 ms at 2,000 in the same
  world, and 5.52 ms at 5,000 at constant density (`docs/design/03-spatial-hash.md` section
  7.1).
- The prototype saw 1.2 to 2.1 ms per step at 1,000 once the particles had clustered, and 0.6
  to 2.2 ms per `measure` call. Eleven samples against 2,000 steps is under 1% overhead.
- Estimate for the default command (1,000 particles, 2,000 steps, 5 seeds): 2.5 to 4.5 s per
  seed, so about 3 to 5 s wall time on five or more cores and 12 to 22 s on one. The
  implementer records the real figure.
- For fast search loops, shrink the world and the count together, for example
  `--particles 300 --world 876x493 --steps 500 --burn-in 300` (same density, roughly 15 times
  less work).

**Lines for `CLAUDE.md` under "Commands":**

```bash
cargo run -q --release -p gameofme-runner -- rules/sample.toml            # metrics as JSON, 5 seeds
cargo run -q --release -p gameofme-runner -- rules/sample.toml --seeds 1-3 --steps 500 --burn-in 300 --particles 300 --world 876x493
cargo run -p gameofme -- 42 --rules rules/sample.toml                     # the app with a rule file
```

Milestone 3 noted the grid runs as fast in the dev profile as in release. If the implementer
measures the same for the runner, drop `--release` so it shares the test build.

### 1.7 Reproducibility

- **The promise:** the same binary on the same machine, given the same arguments and the same
  file bytes, prints byte-identical stdout, whatever `--jobs` is.
- **Floats** are written by `serde_json`: the shortest decimal text that round-trips. `dt` is
  serialized as an `f32` (`0.016666668`), metrics as `f64`.
- **Across machines** there is no promise. The one platform-dependent operation is still
  `f32::exp` in `damping` (`sim.rs:201-203`); the metrics add none.
- **Recommendation: do not switch to `libm` now.** There is one machine and no remote. Tests
  assert exact values only for hand-built states with exact arithmetic, and assert equality
  between runs for simulated ones. Rule library documentation in milestone 5 should record
  metric values as approximate.
- If the user wants the cross-machine guarantee, the better route is a small `exp` written in
  the core from basic arithmetic, which keeps the core dependency-free. Either route changes
  the state for every seed in the last bits, so it needs a person at the window and should
  happen before milestone 5 records numbers.

### 1.8 App integration (`crates/app`)

- **Command line:** `cargo run -p gameofme -- [SEED] [--rules PATH]`. The seed stays lenient
  as today (`main.rs:22-25`); `parse_seed` and its tests are unchanged.
- **`main.rs`:** a new `parse_args(&[String]) -> Result<AppArgs, String>` with
  `AppArgs { seed: u64, rules: Option<PathBuf> }`. The file is loaded before the window opens.
  On failure the app prints `error: ...` to stderr and exits with code 1; it does not panic.
- **`simulation.rs`:**
  - `build_simulation(config, seed)` is untouched, so the picture for a seed without a rule
    file cannot change.
  - New `build_simulation_with_rules(config, seed, rules: &RuleSet)` calls
    `Simulation::from_seed`. The colour count comes from the rule set; `config.colours` is
    ignored.
  - `SimPlugin` and `SimState` gain `rules: Option<RuleSet>`. `restart_on_key`
    (`simulation.rs:98-111`) uses it, so `R` keeps the file's rules and advances the seed.
- **Rendering needs no change:** it reads the colour count from `sim.rules().colours()`
  (`render.rs:136`).
- The app gains no simulation logic: it chooses between two builders and the core does the
  rest.
- **Known difference:** for the same seed, the spawn positions with a rule file differ from
  those without, because the random mode draws 36 weights first. Aligning them would change
  the default picture for every seed (open decision 4).

## 2. Decisions and rejected alternatives

**File format and where it is parsed.**

| Option | For | Against |
|---|---|---|
| TOML with `serde` + `toml`, in `crates/rules` (chosen) | Comments and multi-line descriptions; rows of a matrix read as rows; new tables extend it; errors carry line and column for free; agents write TOML reliably | Three third-party crates in our own manifests |
| Hand-written text format in the core | No dependency anywhere | About 400 lines of parser and writer plus a JSON writer, each needing its own error tests; grows again for dynamic rules; a "TOML-like" subset will reject things an agent reasonably writes |
| JSON only | One crate | No comments, so the library cannot annotate its files |
| RON | Comments, Rust-shaped | Less familiar to agents and people; no advantage over TOML here |

- All three crates are already in `Cargo.lock` through Bevy, at `serde` 1.0.230, `toml` 1.2.3
  and `serde_json` 1.0.157, so nothing new is downloaded.
- The core's manifest keeps an empty `[dependencies]`.

**Other choices.**

- **Validation in the core, not the loader.** Rejected: field-by-field checks in the loader
  with the core's errors left coarse. Two copies of the rules would drift.
- **Field paths, not line numbers, for bad values.** Line numbers would need `toml::Spanned`
  wrappers on every number. A path such as "row 2, column 4" is unambiguous in a file this
  small.
- **Metrics in the core, not the runner.** Milestone 8 needs them inside a run, and the app
  may display them.
- **A free `measure` function that allocates per call.** A reusable scratch struct can be
  added when something calls it every step; eleven calls per seed do not need it.
- **Mean kinetic energy per particle, not the total.** The total scales with the particle
  count and cannot be compared across settings. The key says `mean_` so nobody has to guess.
- **Windowed samples, not the final state only and not a full time series.** One state is
  noisy for oscillating rule sets; a series is large and nobody consumes it yet.
- **Runner as a library plus a thin binary.** Evolution will score thousands of candidates;
  spawning a process and writing a file for each would be waste.
- **No `clap`.** Not in `Cargo.lock`; the flags are few.
- **No path, hash or timing in the JSON.** The path and timing would make output depend on how
  and when it was run. A content hash of the rule set is useful for the library and is left
  for milestone 5.

**Left out on purpose:** a `--dt` flag, reading the rule file from stdin, per-colour metrics,
raw component sizes in the JSON, a rule-set hash, a `[run]` table, a metrics display in the
app, the rule name in the window title, mutation helpers, and round-robin spawn colours (still
random per particle, so the deviation across seeds includes a little colour-count noise).

## 3. Verification

Gate for every task: `cargo test`, `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check`, with the actual output reported.

**Core errors and constructors.**

- Every variant's message is distinct and contains its payload (field name, value, row and
  column).
- Each of the six parameters, set to NaN, infinity, negative and subnormal in turn, reports
  its own name.
- A bad weight at a known row and column reports that row and column; with two bad weights the
  row-major first one is reported.
- `World::new` and the timestep reject `f32::from_bits(1)`, `1e-40` and the largest subnormal,
  and accept `f32::MIN_POSITIVE`.
- `spawn_uniform` with `usize::MAX` and `usize::MAX / 8` returns `TooManyParticles` without
  panicking and without drawing.
- `from_seed` equals `spawn_uniform` from `Rng::new(seed)` followed by `Simulation::new`, bit
  for bit, and rejects a bad timestep before allocating.

**Metrics, on hand-built states with exact answers** (build a `Simulation` and take no step):

- No particles: all zeros, empty sizes, empty histogram. One particle: one component of
  size 1.
- Two particles 10 apart with link radius 10.0 are not linked (strictly below); with the next
  `f32` above 10 they are.
- Two particles at 1 and 99 in a 100-wide world with link 5 are linked across the seam; the
  same on the y axis and at a corner.
- A chain of 12 particles 4 apart with link 5 is one component; removing the middle one gives
  6 and 5.
- Minimum size: components of 9 and 10 with a minimum of 10 give `cluster_count` 1 and
  `clustered_fraction` 10/19.
- Velocities (3,4) and (0,0): `mean_speed` 2.5, `mean_kinetic_energy` 6.25 exactly.
- Permuting the particles leaves `component_sizes` identical and the two means equal within
  1e-12 relative.
- Link radius 0, negative and NaN link nothing; coincident particles link when the radius is
  positive.
- Differential: on 300 seeded particles after 200 steps, `component_sizes` equals a
  brute-force all-pairs flood fill written in the test, for several radii including ones
  larger than a third of the world.
- `size_histogram`: sizes `[1,1,2,3,4,7,8]` with 26 particles give `[2,2,2,1,0]`.

**Rule file parser.**

- Round trip: `parse(to_toml(f)) == f` with weights compared by bits, for 1, 3, 6 and 256
  colours, extreme legal parameters, and a name and description containing quotes,
  backslashes, newlines and non-ASCII text.
- `rules/sample.toml` loads and equals the value built in code.
- One test per error: empty file; missing `format`; `format = 2` (even with unknown keys
  present); missing `name`; missing each parameter; unknown key at top level and in
  `[params]`; duplicate key; a string where a number belongs; ragged row; non-square matrix;
  empty matrix; 257 rows; weight 1.5, `nan`, `inf`; unordered radii; negative parameter; file
  over the size limit; missing file; a directory; invalid UTF-8. Each asserts the message
  contains the line number or the field path.
- Integer literals are accepted as numbers.

**Runner.**

- Library: `run` twice gives equal reports; `jobs = 1` and `jobs = 4` give byte-identical
  JSON; sample steps for several `(steps, burn_in, sample_every)` triples match a hand list;
  one sample and one seed give deviations of 0; summary means equal the means of the per-seed
  means.
- Command line, as integration tests using `env!("CARGO_BIN_EXE_gameofme-run")` with small
  settings (200 particles, 400x300, 60 steps):
  - the same command twice gives identical bytes;
  - stdout parses as JSON and its full set of key paths equals a list written in the test;
  - stderr is empty on success;
  - each bad flag exits 2 with the flag's name in stderr; each bad file exits 1 with the path
    in stderr; stdout is empty on failure;
  - `--particles 0` and `--steps 0` succeed.
- Behaviour through the metrics (the headless check this milestone exists for), 1,000
  particles at the default world, 3 seeds:
  - the spawn (`--steps 0`) has `clustered_fraction` below 0.05;
  - a one-colour rule set with self-weight 1 ends with a higher `clustered_fraction` than a
    zero matrix, on every seed;
  - the zero matrix ends with `mean_speed` lower than the self-attracting one.
  These directions are predictions. If one fails, report it; do not tune the test until it
  passes.

**App.** `parse_args` cases; `build_simulation_with_rules` gives the file's colour count and
matrix and equals `Simulation::from_seed`; `R` keeps the rules and advances the seed; the
existing twin test and every existing test pass unchanged apart from the added `rules: None`.

**A person at the window** (agents cannot see it):

1. `cargo run -p gameofme`: as before. Six colours, title `seed 1 | 1000 particles`, about 60
   steps per second.
2. `cargo run -p gameofme -- 1 --rules rules/sample.toml`: exactly three dot colours (red,
   green, blue), 1,000 particles, moving.
3. Press `R`: the title shows seed 2 and there are still exactly three colours.
4. `cargo run -p gameofme -- 1 --rules crates/rules/tests/fixtures/still.toml` (two colours,
   zero matrix): exactly two colours; dots push apart briefly and come to rest within several
   seconds. Predicted from the force model, not run.
5. `--rules rules/nope.toml`: no window opens, one `error:` line names the path, exit code 1.
6. `--rules crates/rules/tests/fixtures/bad_weight.toml`: no window, the error names the row
   and column.
7. The step rate in the title stays near 60 in cases 2 and 4.

## 4. Implementation tasks

Tasks 1 and 3 touch different files. After task 1, tasks 2 and 4 are independent of each other
and of 3. Tasks 5 and 7 are independent once 2 and 4 are in; both change `Cargo.lock`.

1. **Detailed `SimError`.** Files: `crates/sim/src/error.rs`, `rules.rs`, `world.rs`,
   `sim.rs`, `particles.rs`, `crates/sim/tests/verifier_findings.rs`.
   - Variants and reporting order per 1.4, without `TooManyParticles`.
   - Done when: the error tests in section 3 pass, every existing test passes after its
     assertion is rewritten (none deleted), and no behaviour other than the error value
     changed.
2. **Stricter inputs, fallible spawn, `from_seed`.** After 1. Files:
   `crates/sim/src/world.rs`, `sim.rs`, `particles.rs`, `error.rs`.
   - Subnormal rejection, `try_reserve_exact`, `TooManyParticles`, `Simulation::from_seed`.
   - Done when: the constructor tests in section 3 pass and the whole existing suite,
     including `crates/app`, passes without edits to any expected state.
3. **Metrics.** Files: `crates/sim/src/metrics.rs` (new), `crates/sim/src/lib.rs` (exports,
   and swap the doc example to draw rules first).
   - Done when: every metrics test in section 3 passes; `crates/sim/Cargo.toml` still has no
     dependencies; the implementer reruns the spawn-versus-evolved comparison of section 1.5
     on at least 8 seeds and reports the table.
4. **Rules crate.** After 1 and the user's answer to decision 1. Files: `crates/rules/` (new),
   root `Cargo.toml` (member), `rules/sample.toml`, `rules/README.md`,
   `crates/rules/tests/fixtures/`.
   - Done when: the parser tests in section 3 pass; `rules/README.md` documents every key and
     the matrix orientation; `cargo tree -p gameofme-sim` shows no dependency.
5. **Runner library.** After 2, 3 and 4. Files: `crates/runner/Cargo.toml`,
   `crates/runner/src/lib.rs`, root `Cargo.toml` (member).
   - `RunSettings`, `run`, aggregation, `Report::to_json`.
   - Done when: the library tests in section 3 pass and `jobs` provably does not change the
     JSON.
6. **Runner command line.** After 5. Files: `crates/runner/src/cli.rs`, `src/main.rs`,
   `crates/runner/tests/cli.rs`.
   - Done when: the command-line and behaviour tests in section 3 pass; the default command on
     `rules/sample.toml` is run in release and in dev, and its wall time and one real output
     are reported.
7. **App flag.** After 2 and 4. Files: `crates/app/Cargo.toml`, `crates/app/src/main.rs`,
   `simulation.rs`, and the test constructors of `SimPlugin` in `hud.rs`, `render.rs`,
   `camera.rs`.
   - Done when: the app tests in section 3 pass; `build_simulation`'s body is unchanged in the
     diff; a smoke launch with the `run-app` skill starts with and without `--rules`; the
     window checklist is handed to a person.
8. **Documents and permissions.** After 6 and 7. Files: `CLAUDE.md`, `BACKLOG.md`,
   `docs/design/04-rule-files-runner.md`, `.claude/agents/rule-designer.md`.
   - `CLAUDE.md`: current state, the two new crates, the commands in 1.6.
   - `BACKLOG.md`: the outcome of each carried-over bullet, and close the matrix-orientation
     open decision.
   - This design: append measured timings, one real output and any amendments.
   - `rule-designer.md`: point it at `rules/README.md` and the runner command, and mention
     `--steps 0` as the baseline.
   - The milestone's harness feature is an allow-list for the runner and cargo commands in
     `.claude/settings.json`; a settings change needs the user's approval.
   - Done when: the files match the code and every pasted number is real.

## 5. What the verifier should try to break

- **Malformed files:** empty; only comments; a byte-order mark; Windows line endings; invalid
  UTF-8; a 100 MB file; a directory; a file with no read permission; a matrix nested three
  deep; a row holding a table; 257 rows; one row of 300 entries; numbers such as `1e999`,
  `-0.0`, `1_000`, `0x10`, `+inf`, `-nan`; a name that is a number; `[params]` given twice;
  `format = 1.0`; `format = "1"`.
- **Error quality:** for every rejected file, does the message alone let you fix it? Any
  message without a line number or a field path is a finding.
- **Round trip:** generate thousands of random valid rule sets (weights on the limits,
  subnormal-adjacent parameters, 256 colours), write and re-read, compare by bits.
- **Command line:** `--particles` of `18446744073709551615`, `1000001`, `-1`, `1e3`; `--world`
  of `0x0`, `1600`, `1600x`, `NaNxNaN`, `infx1`, `1e-45x1`; `--seeds` of `5-1`, `1-`, `1,,2`,
  `1-100000`, `0`, `18446744073709551615`, a repeated seed; `--sample-every 0`; `--burn-in`
  above `--steps`; `--link-radius` of `nan`, `inf`, `-1`; `--jobs 0`; a flag with no value; a
  flag given twice; two positional arguments; none. No panic, no hang, no allocation in the
  gigabytes, exit code 1 or 2 as specified, nothing on stdout.
- **Reproducibility:** run the same command 20 times, with `--jobs` 1, 2 and 8, under CPU
  load; all outputs must be byte-identical. Diff a dev build's output against a release
  build's and report whether they match (not promised, but worth knowing).
- **No NaN or infinity in the JSON** under extreme but legal parameters: `max_speed` of
  `f32::MAX`, a huge world, zero friction, all radii zero.
- **Metrics:** compare `measure` with an independent brute-force clustering over many seeds,
  radii and world shapes, including link radii above a third of the world, strips, and all
  particles at one point. Shuffle particle order and compare the sizes.
- **Mutations that must turn a test red:** `<` to `<=` in the link test; dropping the wrap
  (plain subtraction in place of `World::delta`); linking only `j > i + 1`; off-by-one in the
  minimum size; population deviation changed to sample deviation; sampling anchored on
  `burn_in` instead of the last step; matrix flattened column-major; the format probe removed;
  results written in completion order instead of seed order.
- **Vacuous behaviour tests:** confirm the three behaviour assertions fail when the rule sets
  are swapped.
- **Architecture rules:** `crates/sim/Cargo.toml` has no dependencies; no `Instant`,
  `SystemTime` or thread use under `crates/sim/src`; no `hypot`, `powf`, `ln` or `log2` in
  `metrics.rs`; no simulation arithmetic in `crates/app`; `build_simulation` unchanged.
- **App:** the seven window checks, and `--rules` with no path, given twice, and before and
  after the seed.

## 6. Open decisions for the user

Work proceeds on the recommended defaults, except decision 1, which blocks tasks 4 to 7.

1. **Add `serde`, `toml` and `serde_json` to our own crates?** Recommended: yes, in
   `crates/rules` and `crates/runner` only.
   - Exact entries: `serde = { version = "1", features = ["derive"] }`, `toml = "1.2"`,
     `serde_json = "1"`. They resolve to the versions already locked through Bevy (1.0.230,
     1.2.3, 1.0.157).
   - The core stays dependency-free, so no architecture rule is bent.
   - Without them: a hand-written parser, writer and JSON emitter of roughly 400 to 500 lines
     with their own error tests, extended by hand in milestone 7, and a format that only
     resembles TOML.
2. **Must results reproduce across machines?** Recommended: no; same build and machine only.
   - If yes, write a small `exp` in the core; do not add `libm` to it. That changes every
     seed's state in the last bits, needs a look at the window, and should happen before
     milestone 5 records metric values.
3. **Should a rule file carry run settings (world, particle count)?** Recommended: no; they
   are flags, and the JSON echoes them.
   - The catch is that a library entry's documented metrics depend on settings recorded
     elsewhere. An optional `[run]` table of suggested settings would fix that later without a
     format change.
4. **Should a seed give the same spawn with and without a rule file?** Recommended: leave it.
   Today the random mode draws its 36 weights first, so positions differ between the two
   modes. Aligning them changes the default picture for every seed.
5. **Cluster definition defaults: link radius `0.75 * r_repel`, minimum size 10, all colours
   together.** Recommended: accept, and let the `rule-designer` report if they mislead. They
   rest on four random rule sets at one density.

Closed by this design, for the record: the matrix orientation matches the reference, so the
"may read transposed" open decision in `BACKLOG.md` can be removed.

## 7. Results (2026-12-11)

### 7.1 Measured

Default command, `cargo run -q --release -p gameofme-runner -- rules/sample.toml` (1,000
particles, 1600x900, 2,000 steps, seeds 1 to 5, 11 samples per seed), Apple M1 Pro, 10 cores:

| Build | Default `--jobs` | `--jobs 1` |
|---|---|---|
| release | 2.5 s | 11.0 s |
| dev | 2.9 s | 12.9 s |

All of these print the same bytes (sha1 `884b45e7…`, 6,187 bytes), so on this machine the dev
and release builds agree as well. The verifier ran one fixed command 123 times across `--jobs`
1, 2 and 8, both builds, under CPU load: one checksum.

Behaviour through the metrics, 1,000 particles, default world, seeds 1 to 3, `last` values:

| Rule set | Spawn clustered fraction | Clustered fraction after 2,000 steps | Mean speed after 2,000 steps |
|---|---|---|---|
| one colour, self-weight 1 | 0.0 | 0.956 / 0.958 / 0.973 | 2.6e-3 / 1.0e-2 / 2.2e-3 |
| one colour, zero matrix | 0.0 | 0.0 / 0.0 / 0.0 | 1.2e-27 / 1.0e-7 / 8.5e-6 |

Both are nearly at rest by step 2,000, so the speed comparison holds but says little.

What a careless command costs (nothing but `--steps` and the particle count is capped):

| Command on `rules/sample.toml` | Cost |
|---|---|
| `--particles 1000000 --steps 0 --seeds 1` | 57 s for the one spawn sample |
| `--particles 100000 --steps 1 --burn-in 1 --seeds 1` | 12.5 s for one step |
| `--particles 20000 --steps 0 --seeds 1 --link-radius 1600` | 1.5 s per sample |

### 7.2 Verification

Two verifier passes found no bug that breaks a stated claim.

- **Core (errors, constructors, metrics).** State was byte-identical to the previous commit
  over 34,560 configurations. Of 48 mutations, 45 were killed by the implementers' tests; the
  rest (velocity means divided by the component count; the link test squared in `f32`) are
  now killed by `crates/sim/tests/verifier_metrics.rs`. An independent clustering sharing no
  code with `measure` agreed on 44,859 cases.
- **Rules crate, runner, app.** Of 71 mutations, 70 were killed (two only by tests the
  verifier added). The survivor: `main` never passing the loaded rules to `SimPlugin`. Only a
  person at the window catches that (three colours with `rules/sample.toml`).
- The verifier rebuilt the runner's whole JSON document without the runner library and matched
  the binary's stdout byte for byte in three cases.
- From the same file, seed and defaults, the app and the runner build identical particles, and
  the app's metrics at steps 0 and 200 equal the runner's.
- About 100 hostile files and 110 hostile command lines: no panic, one `error:` line each,
  exit code as specified. A 100 MB file is refused from its size in under 10 ms.

Process note: one mutation removed the particle cap, and a test passing `--particles 1000001`
then ran a million particles for 15 minutes until the orchestrator stopped it. A mutation
runner needs a timeout per test command.

### 7.3 Amendments made while building

- **Burn-in default** is `min(1000, --steps)` on the command line; section 1.6 said both
  "default 1000" and "`--steps 0` samples the spawn", which contradict. The library's
  `defaults_for` still gives 1000.
- **`--link-radius`** must be finite and not negative; infinity would print as `null`.
- **Settings are validated before the rule file is opened**, so a bad flag with a missing file
  exits 2.
- **`--steps` is capped** at 10,000,000 (review fix).
- **TOML syntax errors are one line** on both command lines (path, line, column, reason); the
  source snippet is dropped. The shared helper lives in `crates/rules` (review fix; the app's
  first copy lost the whole line for a path containing `|`).
- **`to_toml`** writes the `f32` value `7.038531e-26` at higher precision: it is the one
  positive `f32` whose shortest text does not narrow back from `f64`.
- **Row count is checked before squareness** (review fix), so 257 one-entry rows report the
  colour-count limit.
- **Extension policy** replaces "adding an optional table does not change `format`" in section
  1.2: unknown keys are errors, so any new key or table bumps `format`, and a build reports
  `unsupported format N` for versions it does not know.
- **Numbers narrow from `f64` to `f32`** on load: `1e-46` becomes 0 silently, `1e300` is
  reported as `inf`. `rules/README.md` documents it.
- **Section 1.4's "about 56 assertions"** was an overcount; 22 needed rewriting.
- **App flags:** an argument starting with `-` and not followed by a digit is a flag, so
  `--help` and `-x` are now errors that print the usage line; they used to run seed 1.
