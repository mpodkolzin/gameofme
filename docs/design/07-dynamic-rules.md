# Milestone 7 design: dynamic rules (conversion on contact)

Status: closed to development on 2026-12-19, by the user's decision, after two stages:
conversion on contact (built 2026-12-16 and 2026-12-17) and energy and starvation (section 12,
built 2026-12-18 and 2026-12-19). What is left of the verification (13.1) and the window checks
(13.4) wait in the queue of `BACKLOG.md`, "Batch verification". Per-species traits moved to the
genomic-evolution release. Written 2026-12-16 by the architect, before anything was run: every threshold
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

## 12. Stage 2: energy and starvation (designed 2026-12-18)

Written by the architect on 2026-12-18. It replaces the "Energy and starvation" outline of
section 9; where the two differ, this section holds (the differences are listed in 12.9).
Claims are tagged **[read]** (in the code or documents), **[measured]** or **[reasoned]**.

Every measurement here comes from a scratch prototype, not from the core: a standalone
program with the same force law, step order and conversion rule, and the energy pass proposed
here. Its numbers are statistical evidence only and must be measured again with the real core
in task 7. The open questions of 12.11 stand at their defaults; the user has not answered them.

### 12.0 What was read, and what was measured

**Read in the code:**

- `Simulation::step` (`crates/sim/src/sim.rs`) fills `pending: Vec<(usize, u8)>` in ascending
  target order and applies it after the move. The winner `j` is known inside the closure but
  not recorded.
- `Particles` (`crates/sim/src/particles.rs`) is built before any rule set is known
  (`spawn_uniform` takes a colour count), so only the `Simulation` constructor can fill energy.
- `with_chance_seed` runs after construction, so construction cannot use the chance seed.
- `RuleSet::validated` is the one validation point, and the `with_*` methods use
  struct-update syntax, so a new field is carried automatically.
- `Conversion` has four public fields; 47 struct literals in 19 files build it.
- `gameofme_rules::Probe` hard-codes one optional table (`conversion`); `format_of` and
  `same_file` know only conversions.
- `population::survived` reads only the last record. `RuleSet::participating_colours` names
  only `from` and `to` of conversion rules.
- Three places decide "dynamic" by `conversions().is_some()`: `dynamic_library.rs`
  (`is_dynamic`), `rule_library.rs`, and the save description in `crates/app/src/controls.rs`.
- The golden fingerprint hashes positions, velocities and colours.

**Measured in the prototype.** Colours: 0 predator, 1 prey, 2 grass. Rule: 0 converts 1 into
0. Predator starves to grass, grass to prey, prey has no drain. Drain 1 per second, contact
radius 60, all-zero matrix, 1,000 particles in 1600x900, burn-in 1,000, staggered spawn unless
stated. "Alive" means predators present at the last record. Amplitude and cycles are the
per-seed minimum over the three colours, by section 6's definitions. The setting gives the
conversion probability, then the initial energy of predator and grass.

| Setting | Steps, seeds | Alive | Amplitude | Cycles | Period (steps) |
|---|---|---|---|---|---|
| p 0.002, predator 3, grass 3, no gain | 12,000, 101-120 | 20/20 | 0.11-0.18 | 5-14 | 530-981 |
| same | 60,000, 201-208 | 8/8 | 0.16-0.20 | 40-55 | 673-782 |
| same, 2,000 particles | 6,000, 1-6 | 6/6 | 0.08-0.11 | 1-5 | |
| same, radius 40 | 6,000, 1-20 | 0/20 | | | |
| p 0.008, predator 3, grass 6, no gain | 12,000, 101-120 | 20/20 | 0.27-0.55 | 12-17 | 551-681 |
| same | 6,000, 101-120 | 20/20 | 0.27-0.52 | 3-6 | 601-717 |
| same | 40,000, 201-208 | 8/8 | 0.36-0.51 | 41-60 | |
| same, constant spawn energy | 6,000, 101-120 | 5/20 | | | |
| same, 2,000 particles | 6,000, 1-6 | 6/6 | 0.31-0.43 | | |
| same, 300 particles | 6,000, 1-20 | 13/20 | | | |
| grass 10, p 0.008 / p 0.02 | 6,000, 1-10 | 2/10, 0/10 | | | |
| gain 1.5, no cap | 12,000, 101-120 | 20/20 | 0.28-0.53 | 10-14 | 731-858 |
| gain 1.5, cap 6 / cap 3 | 12,000, 101-120 | 19/20, 16/20 | | | |
| gain 3, no cap | 12,000, 101-120 | 20/20 | 0.07-0.11 | | |
| gain 1.5, cap 6, constant spawn energy | 6,000, 1-20 | 11/20 | | | |
| gain 1.5, cap 6, predator chases prey, prey flees | 6,000, 1-20 | 0/20 | | | |
| the same plus grass weights | 6,000, 1-20 | 4/20 | | | |

No surviving run had a colour at zero on the last record. Starvations ran at about 31,000 to
38,000 per seed over 12,000 steps.

### 12.1 Step semantics

With `E = rules.energy()`, `C = rules.conversions()`, and `energy[i]` the per-particle state:

1. Steps 1 to 4 of section 3.1 are unchanged. The only addition is that for each converted
   `i` the pass also records the winning converter `j` and the rule's `gain`. Decisions read
   start-of-step colours and never read energy.
2. If `E` is `None`: apply the pending colours as today, and nothing else.
3. If `E` is `Some`, after the move, in this order:
   - **Credit.** For each pending entry in list order (ascending target index):
     `energy[j] = (energy[j] + gain).min(f32::MAX)`.
   - **Drain and starve.** For each `i` ascending that is not a pending target, with `c` its
     start-of-step colour and `drain[c] > 0`: `energy[i] -= drain[c] * dt`. If the result is
     `<= 0`, then `colour[i] = starve_to[c]`, `energy[i] = initial[starve_to[c]]`, and the
     `starved` counter rises by one. Pending is ascending, so a cursor finds the targets
     without a lookup.
   - **Convert.** For each pending entry: `colour[i] = to`, `energy[i] = initial[to]`, and
     the `converted` counter rises by one.
4. `steps += 1`.

Consequences:

- **Several prey converted by one predator in a step:** each credits its gain. The sum is
  taken in ascending prey index, so it is fixed and the same for both searches.
- **Converted and due to starve in the same step:** conversion wins. The particle was alive
  in the start-of-step state the decision read, and its energy is reset anyway.
- **A predator on its last energy that eats this step survives:** credit comes before drain.
- **A predator that starves this step still converts this step:** decisions read the old
  colours.
- **Gains credited to a particle that is itself converted are discarded** by its reset.
- **A colour with `drain = 0` never starves,** whatever its energy.
- **`starve_to[c] == c` with a positive drain** refills the energy with no colour change. It
  is allowed and counted as a starvation.
- **`initial = 0` with a positive drain** is a colour that lasts one step. Allowed.

Why the searches stay bit-identical **[reasoned]**: the pending list is already
search-independent (stage 1), and each of the three passes either writes a particle's own
slot or walks that list in order.

**Spawn energy.** At construction, `energy[i] = initial[colour[i]] * spawn_fraction(i)`, where

```rust
// crates/sim/src/rng.rs
const ENERGY_STREAM: u64 = 0x656E_6572_6779_3031;
/// A value in (0, 1] that depends only on the particle index.
pub(crate) fn spawn_fraction(index: usize) -> f32
// = 1.0 - (mix(ENERGY_STREAM ^ index as u64) >> 40) as f32 * (1.0 / 16_777_216.0)
```

It advances no `Rng`, so the spawn stream is untouched. It does not use the chance seed,
because that seed is set after construction, and `with_chance_seed` keeps its documented
meaning. Only step-0 energy is staggered: a particle that changes colour later gets exactly
`initial`.

### 12.2 Decisions

| Point | Decision | Options and trade-off |
|---|---|---|
| Gain | A fixed `gain` per rule, credited to the winning converter. The converted particle gets `initial[to]`. | A transfer of the prey's energy only differs when prey energy varies; here prey has no drain, so it would be a constant. It can be added later as an optional key. One reset rule for every colour change means no special cases. |
| Cap | None. A credit clamps at `f32::MAX` so the step stays finite. | A per-colour `max` is a real lever (stomach size), but measured survival was 20/20 without it against 19/20 and 16/20 with it. A large uncapped gain flattens the cycle (amplitude 0.07-0.11 at gain 3), which the designer controls with `gain` itself. Adding `max` later costs a format bump. |
| Loss | A constant `drain` per second, per colour. | A cost of moving couples energy to the forces, which is interesting for evolution, but stage 1 found the forces barely matter and it adds a key and a second source of starvation to explain. Left out. |
| Zero | `starve_to[c]` with that colour's `initial`. Grass is `initial = delay`, `drain = 1`, no gain. | No timer type and no special case. With `drain = 1` energy reads as seconds of life. |
| Spawn | `initial` times an index hash in (0, 1], always. | A constant is simpler to explain but makes every unfed particle of a colour starve on one step; measured 5/20 alive against 20/20. A file switch (`spawn = "full"`) would be a knob with one bad setting. |
| Order | Credit, drain and starve, convert. | Section 9's "drain, credit, test" needs one more pass and differs only by one step's drain. Testing before the credit would kill a predator that had just eaten. |
| Gain without `[energy]` | Refused (`GainWithoutEnergy`). | Accepting it and ignoring it suits mutation, but a file with `gain` and a forgotten table would silently run as a plain cycle. Cost: parts must be added and removed in order (see 12.3). |
| Negative gain | Refused. | "Poisonous prey" would work with this pass order; left out as unrequested. |
| Energy without conversions | Allowed. | A pure decay chain is valid data, and forbidding it is an extra rule. |
| Satiation, one meal per step | Left out. | Either would make energy feed back into the conversion decision and break "conversions are exactly stage 1". |

### 12.3 Data, in `crates/sim`

```rust
pub struct Conversion { pub by: usize, pub from: usize, pub to: usize,
                        pub probability: f32, pub gain: f32 }   // gain is new

/// Per-colour energy rules. Valid if it exists; lengths are checked against a rule set.
#[derive(Debug, Clone, PartialEq)]
pub struct EnergySet { /* initial: Vec<f32>, drain: Vec<f32>, starve_to: Vec<usize>, private */ }
impl EnergySet {
    pub fn new(initial: Vec<f32>, drain: Vec<f32>, starve_to: Vec<usize>) -> Result<EnergySet, SimError>;
    pub fn initial(&self) -> &[f32];
    pub fn drain(&self) -> &[f32];      // per second
    pub fn starve_to(&self) -> &[usize];
}
impl RuleSet {
    pub fn energy(&self) -> Option<&EnergySet>;
    pub fn with_energy(&self, energy: Option<EnergySet>) -> Result<RuleSet, SimError>;
}
impl Particles { pub fn energy(&self) -> &[f32]; }   // empty without an energy table
impl<N: NeighbourSearch> Simulation<N> {
    pub fn converted(&self) -> u64;   // conversions applied since construction
    pub fn starved(&self) -> u64;     // starvations since construction
}
// metrics.rs: mean energy per colour, 0.0 for a colour with no particle; all zeros without energy
pub fn mean_energy(particles: &Particles, colours: usize) -> Vec<f64>;
```

- `RuleSet` stores `energy: Option<Box<EnergySet>>`. `RuleSet::new` and `random` give `None`.
- `ConversionOutcome` gains `gain`. `pending` becomes a private struct
  `{ target, to, by, gain }`.
- `participating_colours()` also names every colour with `drain > 0` and
  `starve_to != itself`, and that `starve_to`.
- `Particles::new` keeps its signature and leaves energy empty.
- `Simulation::with_search` always fills energy from the rule set (or leaves it empty),
  overwriting whatever came in.
- `set_rules`: with no table in the new rules, energy is cleared. With a table and an empty
  array, it is filled as at spawn. Otherwise it is kept.
- Resuming from a mid-run state is not supported: it would need the step count and the
  energy.

**Validation.**

- `ConversionSet::new` adds, per rule after the probability check: `gain` by the rule of a
  `Params` value.
- `EnergySet::new`: `drain` and `starve_to` have the length of `initial`; then each `initial`
  and `drain` by the `Params` rule, in colour order.
- `RuleSet::validated`, after the conversion checks: the length equals `colours`; each
  `starve_to` is below `colours`; with no energy table every gain's bits are zero.
- Order matters: add energy before conversions with gains, and remove conversions (or zero
  the gains) before removing energy.

**New `SimError` variants:**

- `InvalidGain { rule, value }`
- `GainWithoutEnergy { rule, value }`
- `InvalidEnergyLength { field, len, expected }`
- `InvalidEnergyValue { field, colour, value }`
- `StarveColourOutOfRange { colour, value, colours }`

### 12.4 The rule file, in `crates/rules`

- A build reads formats 1 to 3; `FORMAT_VERSION = 3`.
- `format_of` gives 3 when `energy()` is `Some`, 2 with conversions only, else 1. Every
  existing file's output is unchanged.
- The table check becomes a list of `(table, first version)` pairs,
  `[("conversion", 2), ("energy", 3)]`, probed in that order.
- `gain` is optional in a rule and defaults to 0. It is found after the strict parse, so a
  `gain` in a format 1 or 2 file gives a new
  `RuleFileError::KeyNeedsFormat { key: "gain", needs: 3, found }`.
- The writer emits `gain` on every rule when the rule set has energy, and never otherwise.
- All three `[energy]` keys are required, each an array with one entry per colour.
- `same_file` compares the gains and the energy arrays as bits.
- The parse order is `RuleSet::new`, then `with_energy`, then `with_conversions`.
- `rules/README.md` gets the table, the key, the "energy in seconds when drain is 1"
  convention and the format 3 notes.

Example (starting values from the prototype's "gain 1.5, no cap" row; the rule-designer
tunes):

```toml
# gameofme rule file. Format reference: rules/README.md
format = 3
name = "chain"
description = "Predator (0), prey (1), grass (2). Predators turn prey into predators and gain energy; a starving predator becomes grass; grass regrows into prey."

matrix = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

# A particle of colour `by` within `radius` of one of colour `from` turns it into `to`
# with this probability per step and per pair; `gain` is the energy the converter receives.
[conversion]
radius = 60.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.008, gain = 1.5 },
]

# One entry per colour. A particle loses `drain` energy per second; at zero it becomes
# `starve_to` with that colour's `initial` energy. A colour with drain 0 never starves.
[energy]
initial = [3.0, 0.0, 6.0]
drain = [1.0, 0.0, 1.0]
starve_to = [2, 1, 1]
```

### 12.5 The runner

Only when `--population-every` is set and the rule set has energy, `runs[i].population` gains
an `energy` object (`skip_serializing_if`, so every existing document is byte-identical with
or without the flag):

- `starved` and `converted`: events during steps `burn_in..steps`, read from the core's
  counters.
- `mean`: one array per colour, the mean energy of that colour's particles at each record, 0
  when it has none.

Other points:

- `schema` stays 1. Nothing is added to the summary; the suite reads per-seed figures.
- `survived` is unchanged. Its known weakness (a colour that is momentarily at zero on the
  last record reads as lost) matters more here, because prey and grass can return from zero.
- It did not occur in any measured run. If task 7 sees it, the fix is "every spawn colour is
  reachable from the colours present at the last record through the rules". For rule sets
  whose conversions all have `to == by` (`cycle`, and the static entries) it equals today's
  value. It is not built now.

### 12.6 The app

- **No change to `edit.rs`, `simulation.rs` or `host.rs` logic** **[read]**: edits go through
  `with_matrix` and `with_params`, and switches and saves pass a whole `RuleSet`.
- **What each action does to energy:**
  - A nudge keeps it (`set_rules`).
  - `N` and a library switch rebuild at step 0, so energy is the spawn rule again.
  - `Shift+R` replays exactly: spawn energy depends only on index, colour and table.
  - `R` gives a new spawn.
  - A save writes the rule set and never particle state, so it carries the table and the
    gains but no energies.
- **Panel.** A read-only block after the conversion block, when `energy()` is `Some`:
  - a line `energy`;
  - one line per colour with a positive drain, `   0  start 3  drain 1  -> 2`, with the two
    colour numbers in species colours;
  - at most six, then `+ k more`.
  - Conversion lines gain `  gain 1.5` when the rule set has energy. Without energy the
    model is unchanged.
- **Save description.** The call that passes `conversions().is_some()` becomes "has
  conversions or energy", and the text says both were kept.
- **Left out:** live energy in the panel, drawing energy, editing the table with keys.
- **Gates:** no new dependency; the wasm check stays a gate.

### 12.7 The library box

- `is_dynamic` in both suites becomes `conversions().is_some() || energy().is_some()`.
- `DynamicTarget` gains `starved: Option<(f64, f64)>`, checked on every surviving seed
  against `population.energy.starved`. The row check refuses `Some` on an entry without
  energy and `None` on one with it.
- The quick check's control removes conversions and then energy before asserting zero
  amplitude.
- The entry's row overrides the shape to 12,000 steps: a round is about 650 to 780 steps, so
  6,000 steps hold only 3 to 6 counted cycles **[measured]**.
- Starting limits, to be replaced by measurement on the real core: survival at least 0.8,
  `min_amplitude` at least 0.2, `min_cycles` at least 8, `starved` at least 10,000.

### 12.8 Verification

**Done when,** with the entry at 1,000 particles, 1600x900, 12,000 steps, burn-in 1,000,
`--population-every 10`, tuning seeds 1-20 and then held-out seeds once:

- the box above holds;
- every rule file without `[energy]` ends a run with `starved() == 0` and an empty energy
  array (the exact difference from the static library and from `cycle`);
- the entry with conversions and energy removed has amplitude exactly 0;
- the figures at 2,000 particles at the same density are recorded in `LIBRARY.md` (expected:
  the amplitude does not shrink, where `cycle`'s does). They are reported, not boxed.

**Must stay bit-identical:**

- `golden_state.rs` with its eleven rows untouched.
- Every rule set without energy, compared against the previous commit over the library and a
  set of random configurations, as stage 1 did.
- Runner JSON for every existing file, with and without the flag.
- `to_toml` of every existing file.

**Automated tests.**

- **Core:**
  - grid and all-pairs bit-identical over 500 steps with energy, including energy bits, at
    probabilities 1.0, 0.3 and 0;
  - same seed gives the same state; particle count constant;
  - hand-placed cases: two prey eaten by one predator in a step credit twice; eat on the last
    energy and survive; convert and starve in one step ends as the conversion and counts no
    starvation; a gain to a particle that is itself converted is discarded; a starving
    predator still converts;
  - a timer colour changes on exactly the expected step; `drain = 0` never starves;
    `starve_to == self` refills;
  - `spawn_fraction` reference vectors and its range (0, 1];
  - `set_rules` in its three cases; `with_matrix` and `with_params` keep energy;
  - every new error variant, and the validation order;
  - the counters.
- **Rules:** format 3 round-trips bit for bit; `[energy]` or `gain` in an older format is
  refused with the right message; format 3 without the table loads; an array of the wrong
  length is refused; a table given as a bare array is refused.
- **Runner:** the `energy` object is present only with energy; output is identical across
  `--jobs`; `starved` matches a count made by diffing colours in a hand-checkable run.
- **App:** nudge, `N`, switch and save keep the table and the gains; a nudge keeps the
  energies; `Shift+R` reproduces the runner's counts; the panel block; the wasm check.
- **Golden:** the fingerprint also hashes energy bits (a no-op for an empty array, so
  existing rows hold). A twelfth row for the entry is added in task 7.
- **Benchmark:** no-conversion and conversion-only step times within 3% of before.

**What the verifier should try to break:**

- a second implementation of the energy pass written from 12.1;
- 256 colours;
- a starvation chain with zero `initial`;
- gain `f32::MAX`;
- a permutation of the particle order (expected to change gain-sum rounding, ties and the
  spawn stagger only);
- `set_rules` adding and removing the table mid-run;
- `-0.0` gains on save.

**A person at the window:** three colours visible at once; predator patches leave grass
behind which later turns into prey; `Shift+R` replays; the panel shows the energy block;
after a nudge and `S` the file has `[energy]` and `gain`.

### 12.9 Where this departs from section 9's outline

- **Spawn energy is staggered, not constant.** A constant lost the predators on most seeds
  **[measured]**. The stagger still takes no draw from any `Rng`.
- **Sections 4 and 5 do change shape:** `Conversion` gains a public field (47 literals);
  `ConversionOutcome` and `pending` change; `participating_colours` changes meaning; `Probe`,
  `format_of` and `same_file` are written for one table; a key inside a rule needs a version
  check that the table probe cannot do.
- **Particles are built before a rule set is known,** so the `Simulation` constructor fills
  the energy and `set_rules` has a stated rule.
- **The pass order** is credit, drain and starve, convert, and conversion beats starvation.
- **The dynamic suite assumed "dynamic means conversions"** in three places, and its control
  removed conversions only.
- **The standard 6,000 steps are too short** for a round of about 700 steps.
- **The backlog expected predators to chase prey.** In the prototype, chasing raised contact
  and wiped out the prey base (0/20 and 4/20 alive). The starting file has an all-zero
  matrix.

### 12.10 Implementation tasks, in order

1. **Core data.**
   - Files: `crates/sim/src/rules.rs`, `error.rs`, `lib.rs`; every `Conversion { .. }`
     literal in the workspace gets `gain: 0.0` (mechanical).
   - Scope: 12.3 without the step, the particles field or the counters;
     `participating_colours`.
   - Done: validation tests for each new variant and the stated order pass; `cargo test` for
     the whole workspace passes; the golden test is untouched; clippy is clean.
2. **Core step** (after 1).
   - Files: `crates/sim/src/particles.rs`, `rng.rs`, `sim.rs`, `metrics.rs`, `lib.rs`,
     `crates/sim/tests/energy.rs`, `crates/sim/benches/step.rs`; `golden_state.rs` only to
     hash energy bits.
   - Scope: 12.1, spawn energy, `set_rules`, the counters, `mean_energy`.
   - Done: the core tests of 12.8 pass; eleven golden rows unchanged; benchmark within 3%,
     with the measured figure reported.
3. **Rule files** (after 1; beside 2).
   - Files: `crates/rules/src/lib.rs`, its tests, `rules/README.md`.
   - Scope: 12.4.
   - Done: the rules tests of 12.8 pass; every existing file's `to_toml` text is unchanged.
4. **App** (after 1; beside 2 and 3).
   - Files: `crates/app/src/panel.rs`, `controls.rs` (the save description and tests), tests
     in `edit.rs`.
   - Scope: 12.6. Tests that step with energy wait for task 2.
   - Done: the app tests pass; the wasm check passes; clippy is clean.
5. **Runner** (after 2).
   - Files: `crates/runner/src/lib.rs`, tests.
   - Scope: 12.5.
   - Done: existing pinned JSON tests pass unedited; the new tests of 12.8 pass.
6. **Library scaffolding** (after 3 and 5).
   - Files: `crates/runner/tests/dynamic_library.rs`, `rule_library.rs`.
   - Scope: 12.7, with scaffolding tests using a proof rule set, as stage 1 did.
   - Done: both suites pass with no energy entry, and fail with a clear message for an
     energy file without a row or without a `starved` limit.
7. **The entry** (rule-designer, after 2, 3 and 6).
   - Files: `rules/chain.toml`, `rules/LIBRARY.md`, its row, the twelfth golden row, the
     library-size counts listed in the header of `dynamic_library.rs`.
   - Done: 12.8's "done when" holds on held-out seeds; the figures at 1,000 and 2,000
     particles are recorded; the designer reports whether any non-zero matrix survives and
     whether `survived` or `cycles` misread the real series.
8. **Records.**
   - Files: `CLAUDE.md`, `BACKLOG.md`, an "as built" amendment to this section.
   - Done: they describe what was built, and the window check is listed as pending.

### 12.11 Open questions for the user

1. **Spawn energy staggered by an index hash, not constant?** Default: yes, always.
2. **An energy cap per colour (`max`) now?** Default: no; adding it later is a format bump.
3. **Gain: fixed per rule only, with no transfer of the prey's energy?** Default: yes.
4. **Loss: constant drain only, with no cost of moving?** Default: yes.
5. **The eaten prey becomes a predator** (the fixed-count stand-in for reproduction)?
   Default: yes. The data also allows "prey becomes grass", but then nothing creates
   predators.
6. **The entry's box runs 12,000 steps, not 6,000?** Default: yes, for this row only.
7. **Is an all-zero matrix acceptable for the first entry** if no chasing matrix survives?
   Default: yes, with the designer's attempts recorded. It would again be a gas whose waves
   do not need the forces.
8. **`gain` without `[energy]`: refused, not ignored?** Default: refused.
9. **Entry name.** Default: `chain`.

## Amendment: stage 2 as built (2026-12-19)

Where the code departs from section 12.

- `converted()` counts with or without an energy table.
- The save description takes two flags and names what was kept.
- The loader checks the `[energy]` array lengths against the colour count.
- "Unsupported format" now reads "must be from 1 to 3".
- `GainWithoutEnergy` has a hint. `KeyNeedsFormat` names the key but not the rule.
- The test scaffolding refuses a `starved` limit of `(0, inf)`, and the full-size static control
  also strips energy.
- The runner's `mean` energy covers every record, burn-in included.
- The prototype's finding that chasing kills the chain did not hold on the real step: the entry
  chases.
- The example values were changed: probability 0.004, grass delay 4, a non-zero matrix.

## 13. To do (as of 2026-12-19, after commit `b3987e7`)

Update, 2026-12-22: 13.2 and 13.3 are done. 13.1 and 13.4 moved to the batch verification
queue in `BACKLOG.md`; the lists below are still the detail of what to check. The peak sizes of
13.2 were settled as the median over all rounds of seeds 1-20 from step 1,000 on: 0.84, 0.77
and 0.56.

Stages 1 and 2 are committed and pushed. This is everything still owed on the milestone, in
the order it should be done. Items marked **(person)** need someone at the window or a
decision from the user; agents cannot do them.

### 13.1 Finish verifying stage 2

The verifier of tasks 5 to 7 (runner, scaffolding, `chain`) stopped partway at a usage limit.
One of its files, `crates/runner/tests/verifier_energy_runner.rs`, was finished and is
committed. Still to run:

- `chain` at the box's shape on at least 64 fresh seeds. Spent seeds: 1-20, 101-120, 201-264,
  301-304, 2001-2006.
- `chain` for 200,000 steps or more on several fresh seeds: is a colour ever lost, and when.
- How often `survived` misreads `chain`: a last record with zero prey or grass that would
  return (also at 300 particles in 876x493).
- Sensitivity on at least 32 fresh seeds per nudge: radius, probability, gain, both `initial`
  values and both drains by 10% and 20% each way, and the three matrix weights by 0.1. The
  file's claims rest on 20 seeds.
- The numeric claims in `rules/chain.toml` and its `LIBRARY.md` section, each reproduced or
  not.
- Seeded faults in the box and the scaffolding, and whether a fast test or only the full-size
  suite catches each.
- The benchmark on a quiet machine, `HEAD` against the parent commit: within 3% without
  conversions and with conversions only. Neither verifier could run it under load. Also the
  cost of the energy pass itself (`chain` against `cycle`); the benchmark has no energy row.

### 13.2 Documentation fixes from the last review

- Typical peak sizes are quoted twice with different values for the same run:
  `rules/chain.toml` says 0.83, 0.76 and 0.55; `rules/LIBRARY.md` says 0.84, 0.77 and 0.56.
  The reviewer's own count gives 0.833, 0.764 and 0.555. Have the rule-designer settle which
  definition is meant, and make both agree.
- `rules/LIBRARY.md`, `chain` section: "every colour's drain is 1 per second" is wrong; prey's
  drain is 0. It should say predators and grass.
- `rules/LIBRARY.md`, window checklist: the `cycle` line still calls it "the dynamic entry".
- `crates/runner/tests/dynamic_library.rs`: a scaffolding comment says no file in `rules/`
  has an `[energy]` table yet; the `#[ignore]` reason of the static control still says 6,000
  steps, though `chain`'s control runs 12,000.
- `crates/app/src/main.rs`: a doc comment uses `library: 11 entries` as its example.
- The precision note (`rules/README.md`, `EnergySet` and `Conversion::gain` doc comments):
  add that between about 16,384 and 262,144 the drain runs about 6% slow (1/64 per step
  instead of 1/60).

### 13.3 Records

- An "as built" amendment to section 12. Known departures so far:
  - `converted()` counts with or without an energy table.
  - The save description takes two flags and names what was kept.
  - The loader checks `[energy]` array lengths against the colour count.
  - "Unsupported format" now reads "must be from 1 to 3".
  - `GainWithoutEnergy` has a hint.
  - `KeyNeedsFormat` names the key but not the rule.
  - The scaffolding refuses a `starved` limit of `(0, inf)`, and the full-size static
    control also strips energy.
  - The runner's `mean` covers every record, burn-in included.
  - The prototype's finding that chasing kills the chain did not hold on the real step: the
    entry chases.
  - The design's example values were changed: probability 0.004, grass delay 4, a non-zero
    matrix.
- The status line at the top of this document.
- `CLAUDE.md`, the "Current state" paragraph and the crate descriptions: energy in the core,
  format 3, the runner's `energy` object, the app's energy block, twelve library files, two
  dynamic entries.
- `BACKLOG.md`, milestone 7: stage 2 built, verified and reviewed, with the window check
  pending.

### 13.4 At the window (person)

- **Stage 1:** `cargo run -p gameofme -- 7 --rules rules/cycle.toml`.
  - Does the colour change travel as fronts or flicker everywhere at once?
  - Is a round of about 3 seconds a good pace?
  - A watch of 15 minutes or more may end in one colour; is that acceptable for a library
    entry?
- **Stage 2:** `cargo run -p gameofme -- 1 --rules rules/chain.toml`, two minutes.
  - Do predators visibly close on prey and prey move away, or is it jitter?
  - Does grass sit still?
  - Does the predator colour spread as fronts?
  - Is a round about every 11 seconds?
  - Then seed 225, the shallowest measured run: are its rounds visibly shallower?
- **Panel and save:** the `energy` block and the `gain` values show; after a nudge and `S`,
  the file in `saved-rules/` has `format = 3`, `[energy]` and `gain`.
- **Not this milestone, still open:** milestone 5's nine library entries have never been
  looked at (checklist in `rules/LIBRARY.md`).

### 13.5 Decisions for the user (person)

- **Stage 2's open questions (12.11), all at their defaults.** Question 7 (an all-zero
  matrix) is settled by measurement: the entry chases.
- **Stage 1's open questions (section 11), all at their defaults,** never answered one by
  one.
- **Very large energy never drains.** It is documented but not bounded. Options:
  - leave it documented;
  - bound `gain` and `initial` in validation (rewrites tests that use `f32::MAX`);
  - add the per-colour cap deferred in 12.2 (a format change).
  Matters before milestone 9 mutates gains.
- **`.claude/saved-rules/`:** two stray saves from 2026-12-15, untracked. Keep, move or
  delete.

### 13.6 Known gaps to fix or record later

- `survived` reads the last record only. For `chain`, prey fall to 1 or 2 of 1,000, so a
  healthy run can read as lost. The fix (a colour counts as present if it is reachable through
  the rules from the colours present) is named in 12.5 and not built.
- `chain`'s box does not pin the motion: variants with half the chase or no self weights pass
  it. Only the golden fingerprint catches a changed matrix.
- `row_failures` accepts a `starved` limit that asserts almost nothing (for example
  `at_least(1.0)`); only `(0, inf)` is refused.
- Missing metrics:
  - the lowest count of a colour in the window (the real safety figure for predators);
  - where a colour is (segregation, domains);
  - direction of motion;
  - `amplitude` as the typical swing rather than the largest;
  - `cycles` under-counts when the mean drifts.
- The panel prints `gain`, `initial` and `drain` unbounded: a value near `f32::MAX` is 39
  digits wide, and `-0.0` shows as `-0`.
- Building a rule set has an order: add energy before gains, zero the gains before removing
  energy. A `with_parts` constructor that validates once would let milestone 9 mutate parts
  independently.
- The boxes of both suites live in test code and must become data before milestone 9.
- Resuming from a mid-run state needs the step count and the energies; not supported.
- `golden_state.rs` and the runner fixtures were recorded on one machine (macOS arm64) and may
  differ elsewhere in the last bits.
- From stage 1, still open:
  - a save after `N` on a converting rule set is named `random-N-NNN.toml`;
  - `[params]` given as a bare array still loads positionally.

### 13.7 Next stage

Per-species traits (section 9): per-colour `force_strength` and `friction` first, carried by
the `with_*` methods; the grid takes the largest radius if radii become per-colour; a stated
rule for `MetricsConfig::for_params`. It starts with an architect's design and the user's
choices.

### 13.8 Handoff (2026-12-19, end of session)

Decided by the user: milestone 7 closes after stage 2. Per-species traits (13.7) are not built
in this milestone; they move to the genomic-evolution release (`BACKLOG.md`, "Next release").
Very large energy stays documented, not bounded. The two stray saves in `.claude/saved-rules/`
were deleted.

Done this session (uncommitted until the user asks):

- 13.2, all items except the two in `rules/chain.toml` and `rules/LIBRARY.md` (peak sizes,
  "every colour's drain", "the dynamic entry"), which wait for 13.1's figures.
- The precision note in 13.2 was wrong as written: between 16,384 and 32,768 the drain runs
  about 5% fast (9/512 per step), not slow; only 32,768 to 262,144 is about 6% slow (1/64).
  Checked by the implementer with the f32 arithmetic and by hand; `rules/README.md` and the
  `EnergySet` doc comment carry the corrected wording.

Not done:

- 13.1 in full. A verifier was started and stopped by the user before reporting; none of its
  figures were kept and it left no files. Restart it from 13.1 (the benchmark on a quiet
  machine, separately). Its seeds were never reported, so treat the list in 13.1 as the only
  spent seeds.
- Then: the rule-designer fixes `chain.toml` and `LIBRARY.md` from the figures; a reviewer
  reads the whole diff since `b3987e7`; the records of 13.3; milestone 7 marked done in
  `BACKLOG.md` and `CLAUDE.md`.
- 13.4 (window) is still owed by a person.
