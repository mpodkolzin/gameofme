# Milestone 7 design: dynamic rules (conversion on contact)

Status: the first stage (conversion on contact, tasks 1 to 8) was built on 2026-12-16 and
2026-12-17; the window check is pending, and energy and per-species traits (section 9) are
not started. Written 2026-12-16 by the architect, before anything was run: every threshold
in the body is a starting value, and the measured results are in the amendment "as built"
near the end and in `rules/LIBRARY.md`.

Fixed inputs, decided by the user on 2026-12-16: conversion on contact with a fixed particle
count, as a general list of rules; the pure cycle first, energy later; a probability per
conversion where 1.0 means certain; the population series in the runner first; per-species
traits after conversion. The questions in section 11 are open, each with a default.

## 0. Summary

A rule set gains an optional list of conversion rules: "a particle of colour `by`, in contact
with one of colour `from`, turns it into `to` with probability `p`". The particle count stays
fixed.

- Conversions are decided from the state at the start of a step and applied after the move.
- The random draw is a stateless hash of (seed, step, target index, converter index), so it
  does not depend on visiting order and touches no `Rng` stream.
- A rule set without conversions takes exactly today's arithmetic.
- The runner gains an on-request per-colour population series and figures derived from it.
- The first library entry is a three-colour cycle with no energy.

## 1. Goal and non-goals

**Goal.** One dynamic mechanism that is expressible in a rule file, deterministic, and
measurably different from every static entry.

**Left out of this stage:**

- Energy and starvation, and per-species traits (outlined in section 9).
- Birth and death with a varying particle count.
- Spontaneous (contact-free) transitions.
- A contact radius per rule.
- Editing conversion rules in the panel, and live population counts in the panel.
- Alignment forces.
- Using the population figures as a fitness function (milestone 9).

## 2. What was read, and what is assumed

**Read in the code:**

- **The step.** `Simulation::step` in `crates/sim/src/sim.rs:94-166` computes all forces from
  the old state in one pass, then integrates. Each particle `i` visits its candidates `j` in
  strictly ascending order under both searches; this is the `NeighbourSearch` contract in
  `neighbours.rs:7-25`. The search is prepared with `r_attract`.
- **The seed.** `Simulation` does not keep its seed. `from_seed` (`sim.rs:45-56`) makes an
  `Rng`, spawns and drops it.
- **Random-rules mode.** The app's `build_simulation` (`crates/app/src/simulation.rs:40-51`)
  uses `Simulation::new`, not `from_seed`.
- **Rule sets.** `RuleSet` has private fields and one validating constructor
  (`crates/sim/src/rules.rs:92`).
- **Edits.** `edit::nudge` ends in `RuleSet::new(colours, matrix, params)` and
  `edit::randomised` in `RuleSet::random` (`crates/app/src/edit.rs:206,212`).
- **Carrying rules.** Library switch, save and `--rules` all pass a whole `RuleSet`
  (`controls.rs`, `host.rs:103,115`), so they carry any new field for free.
- **Drawing.** `update_particle_mesh` (`crates/app/src/render.rs:126-143`) rebuilds the colour
  attribute from `particles.colours()` every frame.
- **The panel.** `panel_model` is documented as unchanged from frame to frame while running
  (`panel.rs:146-150`).
- **Rule files.** `parse` probes `format` first and then parses strictly with
  `deny_unknown_fields`; `to_toml` writes `format = {FORMAT_VERSION}`
  (`crates/rules/src/lib.rs`).
- **The format policy.** `rules/README.md` ("Extension policy") says every addition bumps
  `format`. `docs/design/04-rule-files-runner.md` says the opposite ("adding an optional table
  does not change it").
- **The runner.** It samples only after burn-in, every 100 steps by default, and keeps no
  series (`crates/runner/src/lib.rs:617-679`). `SCHEMA_VERSION`'s doc says consumers must
  ignore unknown keys.
- **The golden test.** `crates/runner/tests/golden_state.rs` pins ten fingerprints and asserts
  `GOLDEN.len() == 10`. The file is untracked in git.
- **The library suite.** `crates/runner/tests/rule_library.rs` requires a `TARGETS` row (a box
  of cluster metrics, plus a drift check) for every file in `rules/`.

**Assumed, not checked:**

- A three-colour cycle can coexist at 1,000 particles for a useful share of seeds.
- An extra branch in the force loop costs under 3% when there are no conversions.
- No test outside those listed matches `SimError` exhaustively.

## 3. The model

### 3.1 Step semantics

With `s = step_count()` before the step and `C = rules.conversions()`:

1. Prepare the search, as now.
2. In the force pass, for particle `i` and each candidate `j != i`, compute `d` exactly as
   now. **Before** the existing `d == 0.0 || d >= r_attract` return, test the conversion:
   - Let `rule = C.lookup(by = colour[j], from = colour[i])`, using start-of-step colours.
   - `j` converts `i` if the rule exists, `d < C.radius` (coincident particles are in
     contact), and `chance(chance_seed, s, i, j) < rule.probability`.
   - Among the successful `j`, the **nearest** wins; on an exact tie in `d`, the lower `j`.
     In code: replace the best only when `d` is strictly smaller, since `j` ascends.
   - Record `pending[i] = rule.to`.
3. Compute the force with the old colours, unchanged.
4. Damp and integrate, unchanged. A converted particle keeps its position and velocity.
5. Apply `colours[i] = pending[i]` for every recorded `i`, then `steps += 1`.

When `C` is `None`, or no rule has `from == colour[i]`, the conversion code is skipped for
that `i` and no arithmetic changes. Conversions are simultaneous: in one step A may convert B
while B, by its old colour, converts C.

### 3.2 The draw

In `crates/sim/src/rng.rs`:

```rust
/// A uniform value in [0, 1) that depends only on its arguments.
pub(crate) fn chance(seed: u64, step: u64, target: usize, source: usize) -> f32
```

It is defined as follows, with `mix(z) = Rng::new(z).next_u64()` (the frozen SplitMix64
round):

- `h = mix(seed ^ 0x636F_6E76_6572_7431)` (the stream tag for conversion; later mechanisms
  take other tags)
- `h = mix(h ^ step)`, then `h = mix(h ^ target as u64)`, then `h = mix(h ^ source as u64)`
- the result is `(h >> 40) as f32 * (1.0 / 16_777_216.0)`

Why this meets the constraints:

- It holds no state, so it cannot depend on visiting order or on the search.
- It advances no `Rng`, so the spawn stream and the random-rules stream are untouched by
  construction.
- `p = 1.0` always converts (the value is below 1) and `p = 0.0` never does.

A reference-vector test pins it.

`Simulation` gains a `chance_seed: u64` field. `from_seed` sets it to `seed`; `new` and
`with_search` set 0. Two additions let the grid and all-pairs twins in tests share a value:

```rust
pub fn with_chance_seed(self, seed: u64) -> Self
pub fn chance_seed(&self) -> u64
```

### 3.3 Decisions

| Point | Decision | Why, and what was rejected |
|---|---|---|
| Draw granularity | Per (target, converter) pair | More converters in contact raise the rate, which is the mass-action law that cyclic models rest on. One draw per target per step saturates at one contact. |
| Shared `Rng` in the simulation | Rejected | The draw order would depend on which pairs are in contact, and any later mechanism would shift the stream. |
| Several converters | Nearest success wins, tie to lower index | "First in index order" is also deterministic, but it makes the outcome depend on particle numbering. |
| Several rules for one pair | Cannot happen: `(by, from)` is unique, checked at construction | One table lookup, no priority order to explain. |
| Contact radius | Its own value `conversion.radius`, one per rule set, at most `r_attract` | Research names interaction range as the coexistence control. `r_repel` also sets the spacing of particles, so tying the two would couple reach to packing. The bound is what the prepared search guarantees. |
| Velocity | Kept | The same body is relabelled; no new draw; forces change from the next step. |
| `probability = 0` | Allowed | A disabled rule is a useful value for editing and for mutation later. |

## 4. Data, in `crates/sim`

```rust
/// One rule: `by` in contact with `from` turns it into `to`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Conversion { pub by: usize, pub from: usize, pub to: usize, pub probability: f32 }

/// A contact radius and at least one rule. Valid if it exists.
#[derive(Debug, Clone, PartialEq)]
pub struct ConversionSet { /* radius: f32, rules: Vec<Conversion>, private */ }
impl ConversionSet {
    pub fn new(radius: f32, rules: Vec<Conversion>) -> Result<ConversionSet, SimError>;
    pub fn radius(&self) -> f32;
    pub fn rules(&self) -> &[Conversion];
}

impl RuleSet {
    pub fn conversions(&self) -> Option<&ConversionSet>;
    /// A copy with this one part replaced and every other part kept, revalidated.
    pub fn with_matrix(&self, matrix: Vec<f32>) -> Result<RuleSet, SimError>;
    pub fn with_params(&self, params: Params) -> Result<RuleSet, SimError>;
    pub fn with_conversions(&self, c: Option<ConversionSet>) -> Result<RuleSet, SimError>;
}
```

- `RuleSet::new` and `RuleSet::random` keep their signatures and give `conversions = None`,
  so no existing call site changes.
- The three `with_*` methods are written with struct-update syntax
  (`RuleSet { matrix, ..self.clone() }`), so a field added later (traits, energy) is carried
  without touching them. This is the structural fix for the dropped-field problem.
- `None` is the only representation of "no conversions": an empty rule list is rejected.
  Equality and round-trip therefore stay canonical.

**Validation order.**

- `ConversionSet::new` checks:
  1. the radius, by the same rule as a `Params` value;
  2. the list is not empty;
  3. per rule in order: `from != to`, the probability is in `[0, 1]`, and `(by, from)` does
     not repeat.
- `with_conversions`, `with_params` and `with_matrix` check `by`, `from` and `to` below
  `colours`, and `radius <= r_attract`.

**New `SimError` variants**, each naming the rule index and the value:

- `InvalidContactRadius { value, r_attract }`
- `NoConversions`
- `ConversionColourOutOfRange { rule, field, value, colours }`
- `ConversionWithoutEffect { rule }`
- `InvalidProbability { rule, value }`
- `DuplicateConversion { rule, first }`

The fields are `usize` so the core, not the rules crate, rejects 300. The step uses a private
dense table indexed `[from * colours + by]`, built at construction.

**In `metrics.rs`:** `pub fn colour_counts(particles: &Particles, colours: usize) -> Vec<u32>`.
It is a separate function, not a `Metrics` field: it costs O(n) and must not pay for a
cluster pass.

## 5. The rule file, in `crates/rules`

**The format conflict, settled: the README's policy stands, and the writer emits the lowest
version that can express the value.**

- A build reads `format` 1 and 2.
- `to_toml` writes `format = 1` when `conversions()` is `None`, so every existing file
  round-trips byte for byte, and `format = 2` otherwise.
- `[conversion]` in a `format = 1` file is an error that says the table needs `format = 2`.
- A `format = 2` file without the table loads.

Rejected: an optional table under `format = 1`. An older build would report an unknown key
instead of `unsupported format 2`, which is the case the policy exists for, and the bump
costs existing files nothing. The sentence in design 04 is superseded; the README gets the
"lowest version" rule and the new keys.

`FORMAT_VERSION` becomes 2, documented as the newest version read.
`pub fn format_of(rules: &RuleSet) -> u32` gives the version written.
`crates/rules/tests/rule_files.rs:318` asserts on the constant and must use `format_of`.

**Shape.** `radius` and all four keys of a rule are required; there are no hidden defaults.

```toml
# gameofme rule file. Format reference: rules/README.md
format = 2
name = "cycle"
description = "Three colours; each converts the next on contact. Weights are placeholders."

matrix = [
    [ 0.3,  0.6, -0.4],
    [-0.4,  0.3,  0.6],
    [ 0.6, -0.4,  0.3],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

# A particle of colour `by` within `radius` of one of colour `from` turns it into `to`
# with this probability per step and per pair; 1.0 is certain.
[conversion]
radius = 20.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.2 },
    { by = 1, from = 2, to = 1, probability = 0.2 },
    { by = 2, from = 0, to = 2, probability = 0.2 },
]
```

`to_toml` writes this layout, one rule per line. `parse(to_toml(f)) == f` must hold bit for
bit. `RuleFile` does not store the version.

## 6. The runner

**The population series is on request.** `RunSettings` gains `population_every: Option<u64>`,
default `None`; the flag is `--population-every N`. When it is absent the JSON is
byte-identical to today's, because the new keys use `skip_serializing_if`. `schema` stays 1,
since keys are only added.

Rejected: always on. It would change every pinned document and add about 600 integers per
seed to every static run, for no information.

When set, counts are recorded at steps 0, N, 2N and so on up to `steps`, independently of
burn-in. The cost is O(particles) per record. Validation requires `N >= 1` and at most
100,000 records.

A new module `crates/runner/src/population.rs` holds pure functions over the series. Figures
use the window "records at step >= `burn_in`".

- **`survived`**: every colour present at step 0 is present at the last record.
- Per colour:
  - `min_share`, `max_share`, `mean_share`: count over particles.
  - `amplitude`: `max_share - min_share`.
  - `cycles`: the number of up-crossings minus one, floored at 0. An up-crossing is counted
    when the series goes from below `mean - 0.25 * std` to above `mean + 0.25 * std`.
  - `period_steps`: the mean spacing of the up-crossings; 0 when there are fewer than two.
    This follows the house rule that undefined is 0, never null.
  - `phase`: the circular mean of the delays from colour 0's latest up-crossing at or before
    each of the colour's own, each as a fraction of colour 0's period, in `[0, 1)`; 0 when
    colour 0 has fewer than two up-crossings. (Amended 2026-12-16 after review: the first
    wording was a plain mean, which reports about 0.5 for a colour that is nearly in phase.)
- **Participating colours**: those named as `from` or `to` in a rule; all colours when there
  are no rules.

JSON additions:

- `runs[i].population` holds `every`, `counts` (one array per colour), `survived`,
  `colours` (the per-colour figures), and that seed's `min_amplitude` and `min_cycles`
  (added 2026-12-16 after review, so that a library box can assert on every surviving seed).
- `summary.population` holds `survival_fraction`, and the across-seed `Spread` of two
  per-seed figures: `min_amplitude` and `min_cycles`, each the minimum over participating
  colours.

**Known weaknesses of these definitions**, found by the verifier on hand-built series on
2026-12-16 and left as they are until task 8 has real series to judge them against:

- A regular train of sparse spikes (under about 1/17 of the records) reports 0 cycles: the
  baseline lies inside the band, so the series is never "below". Predator booms may look
  like this.
- An oscillation on a steady trend reports 0 cycles, because the band comes from the whole
  window's mean and deviation.
- `cycles` undercounts: a window of N whole periods reports N-1 or N-2.
- Noise wider than the band adds cycles, so a box needs `min_amplitude` beside `min_cycles`.
- `survived` reads the last record, not the last step, and an empty window (burn-in past the
  last record) gives zeros that read as "nothing swings".
- The summary's spreads cover all seeds, surviving or not.

## 7. The app

- **`edit.rs`.** `nudge` builds its candidate with `rules.with_matrix(..)` or
  `rules.with_params(..)`. `randomised` uses
  `rules.with_matrix(RuleSet::random(..)?.matrix().to_vec())`: `N` gives new weights and keeps
  the conversions. The lower limit of `r_attract` becomes the larger of `r_peak` and the
  contact radius, so a nudge cannot produce a refused rule set.
- **Library switch, save and `--rules`.** No code change; tests prove the conversions survive
  each.
- **Panel.** When `conversions()` is `Some`, a read-only block appears after the parameters:
  one line `conversion  radius 20`, then one line per rule, `0 + 1 -> 0   p 0.2`, with the
  three numbers in their species colours. At most six rules are shown, then `+ k more`.
  Without conversions the model is unchanged, so existing panel tests pass as they are. Live
  counts are left out: they would change the model every frame, against its documented
  property.
- **Random-rules mode.** It keeps `Simulation::new` and a chance seed of 0. It has no
  conversions, and a switch to a library entry rebuilds through `from_seed`.
- **Rendering.** No change.

## 8. Verification

**Done when (measurable).** With `rules/cycle.toml` at the default settings (1,000 particles,
1600x900), 6,000 steps, burn-in 1,000, `--population-every 10`, 20 seeds:

- `survival_fraction >= 0.6`;
- in every surviving seed, each of the three colours has `amplitude >= 0.15` and
  `cycles >= 3`;
- under the same settings each of the nine static entries has `amplitude == 0` exactly for
  every colour, and so does `cycle.toml` with its `[conversion]` table removed.

The three numbers are starting values. The rule-designer measures and the box is set from
held-out seeds, as in milestone 5.

**Automated tests.**

- **Core:**
  - `golden_state.rs` passes with its ten rows untouched.
  - The grid and all-pairs searches stay bit-identical over 500 steps with conversions, at
    probabilities 1.0, 0.3 and 0.
  - Same seed gives the same state; a different chance seed gives a different state.
  - The particle count is constant.
  - A hand-placed two-converter case pins nearest-wins and the tie rule.
  - Simultaneity: a chain A, B, C converts in one step from the old colours.
  - `chance` reference vectors.
  - Every new error variant.
  - `with_matrix` and `with_params` keep the conversions.
- **Rules:** every existing file's `to_toml` output is unchanged; a format 2 file
  round-trips; a format 1 file with the table is refused.
- **Runner:** JSON without the flag is byte-identical (the existing pins); with the flag it
  is identical across `--jobs`; the figures are checked on hand-built series (constant, sine,
  collapse).
- **App:** nudge, randomise, library switch and save each keep the conversions; the saved
  text parses back equal; the wasm check passes.
- **Benchmark:** the step time for a rule set without conversions is within 3% of before.

**What the verifier should try to break:**

- the contact radius equal to `r_attract`, and equal to 0;
- coincident particles;
- a rule whose `by` equals its `from`;
- 256 colours;
- a permutation of the particle order (expected to change only exact ties);
- pausing, single-stepping and `Shift+R` in the app reproducing the runner's counts for the
  same seed;
- a live nudge mid-run.

**A person at the window.** Load `cycle` with `]`:

- colours visibly change on contact;
- domains of one colour invade the next in the cycle's order;
- `Shift+R` replays the same picture;
- the panel shows the conversion block;
- after a nudge and `S`, the saved file contains `[conversion]`.

## 9. Later stages (outline only)

**Energy and starvation** (same milestone, after the cycle is measured):

- `Particles` gains an `energy: Vec<f32>`, empty unless the rule set has an `[energy]` table.
  `Particles::new` keeps its signature.
- The table holds per-colour arrays: `initial`, `drain` (per second) and `starve_to` (a
  colour).
- A converter's gain is an optional `gain` key on a conversion rule.
- Initial energy is `initial[colour]`: a constant, no draw.
- Each step: drain; credit gains in a sequential pass in index order (so `pending` then also
  records the winning `j`); at zero or below, the particle becomes `starve_to[colour]` with
  that colour's initial energy.
- A delay is energy used as a timer, which expresses "grass regrows into prey".
- This becomes format 3 by the same lowest-version rule. Nothing in section 4 or 5 changes
  shape.

**Per-species traits** (second pass):

- A `[species]` table of per-colour arrays, most likely `force_strength` and `friction`
  first, since research suggests the speed cap changes nothing.
- It is carried by the same `with_*` methods.
- The grid takes the largest `r_attract` if the radii become per-colour.
- `MetricsConfig::for_params` and the contact-radius bound need a stated rule (use the
  largest).

## 10. Implementation tasks, in order

1. **Population series.**
   - Files: `crates/sim/src/metrics.rs`, `lib.rs`; `crates/runner/src/lib.rs`, `cli.rs`;
     tests.
   - Scope: `colour_counts`, `population_every`, the flag, and `runs[i].population` with
     `every` and `counts` only.
   - Done: pinned JSON tests pass unedited; a static entry gives constant series; output is
     identical across `--jobs`.
2. **Population figures.**
   - Files: `crates/runner/src/population.rs`, `lib.rs`.
   - Scope: section 6's figures and `summary.population`.
   - Done: the hand-built series tests pass; the nine entries report amplitude 0.
3. **Core data.**
   - Files: `crates/sim/src/rules.rs`, `error.rs`, `lib.rs`.
   - Scope: section 4, without the step.
   - Done: the validation tests pass; `cargo test -p gameofme-sim` and the golden test pass.
4. **Core step.**
   - Files: `crates/sim/src/rng.rs`, `sim.rs`; `crates/sim/tests/`.
   - Scope: section 3.
   - Done: the core tests of section 8, the golden test untouched, and the benchmark within
     3%.
5. **Rule files** (after task 3; may run beside task 4).
   - Files: `crates/rules/src/lib.rs`, its tests, `rules/README.md`, `rules/sample.toml`
     unchanged.
   - Done: the rules tests of section 8 pass.
6. **App** (after task 3).
   - Files: `crates/app/src/edit.rs`, `panel.rs`, tests in `controls.rs`.
   - Done: the app tests pass, the wasm check passes, clippy is clean.
7. **Library scaffolding** (after tasks 2 and 5).
   - Files: `crates/runner/tests/rule_library.rs`, a new
     `crates/runner/tests/dynamic_library.rs`.
   - Scope: split entries by `conversions().is_some()`. Static entries need a `TARGETS` row
     as now; dynamic entries need a row of survival fraction, amplitude and cycles in the new
     file, with the full-size check `#[ignore]`d and a quick one run by default.
   - Done: the suite passes with no dynamic entry, and fails with a clear message for one
     without a row.
8. **The entry** (rule-designer, after tasks 4, 5 and 7).
   - Files: `rules/cycle.toml`, `rules/LIBRARY.md`, the box, and one added row in
     `golden_state.rs` (count 10 to 11, existing rows untouched).
   - Done: section 8's "done when" holds on held-out seeds, with the measured figures
     recorded.
9. **Records.**
   - Files: `CLAUDE.md`, `BACKLOG.md`, `--help` texts.
   - Done: they describe what was built, and the window check is listed as pending.

Before task 3 starts, `golden_state.rs` should be committed. It is untracked today, so a
change to it would not show in a diff.

## Amendment: as built (2026-12-17)

Where the code departs from the text above.

- **Section 3.1.** A candidate that is not strictly nearer than the current best does not
  take its draw. The draw is stateless, so the result is the same as "nearest of the
  successful".
- **Section 3.2 and 7.** Every simulation the app builds carries the run's seed as its
  chance seed, random-rules mode included (`build_simulation` ends in `with_chance_seed`).
  The text above says that mode keeps a chance seed of 0.
- **Section 4.** `InvalidContactRadius` carries `r_attract: Option<f32>`: `None` when the
  radius is checked on its own, `Some` when it is checked against a rule set. The
  conversions and their lookup table sit behind one `Box` in `RuleSet`, to keep the type
  small. `RuleSet::participating_colours()` was added: the colours named as `from` or `to`,
  all colours when there are no conversions; a rule with probability 0 still names its
  colours.
- **Section 5.** A rule written as a bare array is refused. The writer's text for the example
  also carries the comment it puts above every matrix. A save larger than the 4 MiB load
  limit is refused. Hand-formatted library files never round-tripped to their exact bytes,
  only to a stable text; `sample.toml` does.
- **Section 6.** Amended in place (phase, per-seed minimums, known weaknesses).
- **Section 7.** The panel's rule lines are indented three spaces. The status line gives the
  reason when `r_attract` stops at the conversion radius. A save after `N` on a converting
  rule set says in its description that the conversions were kept. `Launch::Run` is boxed.
- **Section 8.** Measured: the grid step without conversions is 1.4% to 2.6% slower. The box
  of `cycle` is survival at least 0.9, `min_amplitude` at least 0.25 and `min_cycles` at
  least 15, set from the tuning seeds and passed once on the held-out seeds. The window item
  "domains of one colour invade the next" is not supported by any measurement: the entry is
  a gas with no clusters, and its waves do not need the forces.
- **Section 10.** The golden test now pins eleven fingerprints; the `cycle` row also guards
  the conversion step and the draw.

## 11. Open questions for the user

1. **If the cycle does not coexist at 1,000 particles.** Default: the rule-designer may raise
   that entry's particle count to 2,000 in its box (the step time allows it), and reports the
   measured survival at both sizes; the app's default stays 1,000.
2. **Where the dynamic entry lives.** Default: in `rules/` with the others, so `]` reaches
   it, with the test split of task 7. The alternative, a separate `rules/dynamic/` directory,
   leaves the static suite untouched but needs app work to reach it.
3. **Does `N` (randomise) keep the conversions?** Default: yes.
4. **Phase lag.** Default: reported in the JSON and in `LIBRARY.md`, not asserted in the box
   until its spread has been measured.
5. **Survival threshold.** Default: 0.6 over 20 seeds as the starting bound, replaced by a
   measured one.
6. **One contact radius per rule set.** Default: yes; a per-rule radius can be added later as
   an optional key.
