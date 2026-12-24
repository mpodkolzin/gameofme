# Milestone 8 design: adaptive rules (hold a clustering target)

Status: built and reviewed 2026-12-23; batch verification and the window check are pending. The
held-out run passed. What was built, the tuning rounds and the departures from this design are in
section 12. The figures in section 2 come from a throwaway probe outside the repository.

## Decided by the user (2026-12-23)

All five questions were answered with their defaults. Section 11 keeps the alternatives.

1. **Target metric:** the share of particles in clusters, not the number of clusters. Default: yes. The measurements argue against cluster count.
2. **Target band:** 0.40 to 0.60. Default: yes.
3. **Saving mid-run:** save the authored rules plus the controller, not the adapted weights. Default: yes.
4. **Library:** no adaptive entry in `rules/` in this milestone. Default: yes.
5. **Harness feature:** a skill that holds the one scoring command. Default: yes.

## 0. Summary

A rule set may carry an optional `[adaptation]` table. Every 20 steps the simulation measures the share of its particles that are in clusters. It then adds one number, the **bias**, to every weight of the matrix. A positive bias makes all colours more attractive, and a negative one makes them less so. A proportional-integral (PI) controller sets the bias so that the share stays in a band.

- The controller runs at the end of `Simulation::step`. `sim.rules()` always returns the rules as authored; the biased matrix is separate, derived state.
- A rule set without the table takes today's arithmetic, and today's JSON is unchanged.
- In the probe, one controller took four poor starts from 0% of readings in the band to at least 98.7% (after step 3,000, seeds 1-4).
- Two library entries (`continents`, `hot-gas`) could not be held. The design reports that failure; it does not hide it.

## 1. Goal and non-goals

**Goal.** A run that starts from a poor rule set reaches a stated band and holds it, shown by the headless runner on held-out seeds, with a control run that does not.

**Left out:**

- Other metrics as targets, several targets at once, and other actuators (single weights, radii, friction).
- Learning or self-tuning gains.
- Editing the controller with keys in the app.
- Resuming a run from a mid-run state, which is not supported today either.
- Per-particle genomes and per-species traits.

## 2. Evidence

### 2.1 Method

**Measured** with a release-built scratch crate at `/private/tmp/claude-501/s/772480484137/scratchpad/m8/probe` (binary `/private/tmp/claude-501/s/772480484137/scratchpad/m8/target/release/probe`). It depends on `crates/sim` and `crates/rules` by path and changes rules with `set_rules`.

- Settings: 1,000 particles, 1600x900, dt 1/60, link radius 18.75, minimum cluster size 10.
- Seeds: 1-4 or 1-2, as stated. Seeds 1-8 were used once, for the small setting. Seeds 101-120 were not used.
- Command shapes:
  - `probe static <rule> <actuator> <values> <seeds> 1500 500`
  - `probe stair <rule> bias <values> 4 1200 600`
  - `probe control <rules> <low> <high> <ki> <kp> <every> <smoothing> 2 <steps> <judge-from> 1 <seeds>`

The probe's `ki` is per reading. The design's is per second, so with 20-step readings **0.02 per reading is 0.06 per second**.

**Read:** the code, `rules/README.md`, `rules/LIBRARY.md`, and design 07 in part (its summary, section 13.6 and the seed lists). Statements marked *reasoned* were not measured.

### 2.2 What moves the metric (static runs, seeds 1-4)

Cells are clustered share / cluster count, each a mean over seeds.

| Bias | `boil` | `chasers` | `drifters` | `herds` |
|---|---|---|---|---|
| -0.2 | 0.007 / 0.6 | 0.003 / 0.3 | 0.005 / 0.3 | 0.080 / 6.0 |
| -0.1 | 0.053 / 4.2 | 0.017 / 1.4 | 0.017 / 1.5 | 0.333 / 17.9 |
| 0 | 0.407 / 20.4 | 0.099 / 7.4 | 0.097 / 7.3 | 0.718 / 22.7 |
| +0.1 | 0.945 / 27.6 | 0.430 / 22.5 | 0.503 / 23.7 | 0.957 / 30.7 |
| +0.2 | 0.986 / 28.4 | 0.794 / 27.5 | 0.865 / 34.3 | 0.985 / 33.5 |

- **Bias** raises the clustered share steadily until it saturates near 1, over a range of about 0.3.
- **`frost`** (all weights equal) behaves like a switch: 0.000 up to bias +1.0, and 0.964 at +1.2.

The other actuators are worse:

| Actuator | Clustered share |
|---|---|
| Matrix scale, 0 to 2, on `boil` | 0, 0.15, 0.43, 0.41, 0.38, 0.34: not monotonic |
| Friction, 0.5 to 8, on `boil` | 0.05, 0.17, 0.41, 0.71, 0.65: not monotonic |
| Friction, 0.5 to 8, on `chasers` | 0.02 to 0.39: monotonic, but stops short of the band |
| Force strength, 25 to 400, on `boil` | 0.60 to 0.26: monotonic, narrow |
| `r_attract`, 60 to 130, on `boil` | 0.35 to 0.50: monotonic, weak, and costs step time |

### 2.3 Is it reversible? (one run, bias stepped up then down, seeds 1-4)

| `chasers` bias | Up: share / count | Down: share / count |
|---|---|---|
| 0 | 0.096 / 7.1 | 0.204 / 11.4 |
| +0.1 | 0.411 / 21.7 | 0.656 / 23.3 |
| +0.2 | 0.807 / 27.2 | 0.810 / 25.5 |
| +0.4 | 0.958 / 22.9 | 0.983 / 15.2 |
| +0.8 (top) | 0.975 / 19.6 | |

- **Clustered share is reversible with a lag.** It returns to about 0 at -0.2 in `chasers` and `boil`, and `frost` goes back to 0.000. Feedback can correct the lag, so holding is possible.
- **Cluster count is not a safe target.** It first rises with bias and then falls as clusters merge. A count of about 20 occurs at bias +0.1 and again at +0.8. The controller's correct direction therefore depends on history.
- **`continents` is the exception.** Its clustered share stayed at 0.997 or above for every bias from 0 to -1.2. The bodies split into more pieces but never dissolved.

### 2.4 Closed loop

Target 0.40 to 0.60, 6,000 steps. **Held** is the share of readings after step 3,000 that are in the band. **Reach** is the first of 10 consecutive in-band readings. Gains are per second. All rows read every 20 steps without smoothing, except the integral-only row at 0.30, which used smoothing 0.3.

| Gains (integral, proportional) | `chasers` | `drifters` | `frost` | `droplets` |
|---|---|---|---|---|
| none (control; seeds 1-2, 4,000 steps, held after 2,000) | 0 | 0 | 0 | 0 |
| **0.06, 0.1**: held, lowest seed | 0.987 | 1.000 | 0.993 | 1.000 |
| **0.06, 0.1**: latest reach | 560 | 500 | 3,040 | 2,300 |
| 0.15, 0.2: held, lowest seed | 0.987 | 1.000 | 0.147 | 1.000 |
| 0.06, 0.4: held, lowest seed | 0.987 | 1.000 | 0.047 | 1.000 |
| 0.30, integral only: held, lowest seed | 0.620 | 0.727 | 0.020 | 0.033 |

- **Long hold.** With 0.06 and 0.1 for 20,000 steps on seeds 1-2, the lowest held share was 0.982.
- **The trade-off for the optimiser is real.** Higher gains reach the band sooner on `chasers`, `drifters` and `droplets`, and lose `frost`.
- **Smoothing is not needed.** The raw reading worked at least as well.
- **Frozen bias.** With the bias frozen at step 3,000, the lowest held share was 0.973 on `chasers`, 0.907 on `drifters`, 1.000 on `droplets` and 0.160 on `frost`. For `frost`, holding needs the loop and not just a better constant.
- **Other bands** (seeds 1-2, lowest seed):
  - 0.20 to 0.30: 0.77 to 1.00.
  - 0.65 to 0.85: 1.00 on `chasers` and `drifters`, 0.46 on `droplets`.
- **Conversions and energy** (seeds 1-2): `cycle` held 1.00 and `chain` at least 0.987, with all three colours alive at step 6,000. The motion changed a lot, though: `cycle`'s mean speed went from about 18 to 0.3. Holding a metric does not preserve a behaviour.

**What failed:**

- **`continents`** (gains 0.15 and 0, smoothing 0.3): the bias went to its limit of -2 and the share stayed near 0.97.
- **`hot-gas`** (0.06, 0.1): held 0.15 to 0.18. Groups merge into a few fast trains, and the bias swings.

### 2.5 Cost (seed 1, after 1,000 steps)

| Rule set | One step | One reading |
|---|---|---|
| `frost` | 1.27 ms | 0.19 ms |
| `droplets` | 1.09 ms | 0.31 ms |
| `boil` | 1.60 ms | 0.31 ms |
| `continents` | 9.51 ms | 6.10 ms |

At one reading per 20 steps the average cost is about 0.015 ms per step, with a spike of about 0.3 ms, against a budget of 16.7 ms. For `continents` the spike makes a step about 15.6 ms, close to the budget.

## 3. The model

After the step's existing work and after `steps += 1`, if the rule set has an adaptation and `steps % every == 0`:

```text
y        = measure(self, MetricsConfig::for_params(authored params)).clustered_fraction
period   = every * dt                                  (seconds, f64)
error    = (low + high) / 2 - y
integral = clamp(integral + integral_gain * period * error, -bias_limit, bias_limit)
bias     = clamp(integral + proportional_gain * error,      -bias_limit, bias_limit)
weight in force[k] = clamp(authored weight[k] + bias, -1, 1)
```

- The new weights apply from the next step. Bias and integral start at 0. There is no reading at step 0.
- The bias is always added to the **authored** weights, never to already biased ones. So clamping loses nothing: when the bias returns to 0, the authored matrix is back.
- **Saturation.** The integral is clamped to the same limit, so it cannot wind up. If the target cannot be reached, the bias sits at its limit and the runner reports that.
- **Speed of change.** The integral moves at most `integral_gain * |error|` per second. The proportional part moves with the reading.
- **Both gains at 0** means "measure but never act". That is the control run, and it needs no extra code.
- **Determinism.** The loop uses no random draws and no `exp`. `measure` always uses its own grid, so `SpatialGrid` and `AllPairs` stay bit-identical.

## 4. Data and API, in `crates/sim`

New module `adaptation.rs`:

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adaptation {
    pub low: f32,               // 0 <= low < high <= 1
    pub high: f32,
    pub every: u32,             // steps between readings, at least 1
    pub integral_gain: f32,     // bias per second per unit of error, >= 0
    pub proportional_gain: f32, // bias per unit of error, >= 0
    pub bias_limit: f32,        // in [0, 2]
}
impl Adaptation {
    pub fn validate(&self) -> Result<(), SimError>;
    pub fn contains(&self, reading: f64) -> bool; // compares as f32, both ends included
    /// The control law, and the only place it lives. Returns (integral, bias).
    pub(crate) fn update(&self, integral: f64, reading: f64, period: f64) -> (f64, f32);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptationStatus { pub reading: Option<f64>, pub bias: f32 }
```

- `contains` compares as `f32` because `0.4f32` is slightly above 0.4, so an `f64` comparison would exclude a reading of exactly 0.4.
- `validate` checks fields in declaration order, then `low < high`. Floats follow the existing `is_valid_value` rule.
- New errors: `SimError::InvalidAdaptation { field: &'static str, value: f64 }` and `SimError::EmptyAdaptationBand { low: f32, high: f32 }`.

`RuleSet` gains a private `adaptation: Option<Adaptation>` and:

```rust
pub fn with_adaptation(&self, adaptation: Option<Adaptation>) -> Result<RuleSet, SimError>;
pub fn adaptation(&self) -> Option<&Adaptation>;
/// The rule set a run is using at this bias: biased matrix, no adaptation, the rest kept.
/// The bias must be finite and in [-2, 2]; otherwise InvalidAdaptation { field: "bias", .. }.
pub fn adapted(&self, bias: f32) -> Result<RuleSet, SimError>;
```

`validated()` checks the adaptation last. The other `with_*` methods carry it through struct update, as they do for energy.

`Simulation` gains one boxed optional field holding `integral`, `bias`, `reading` and the rule set in force, and:

```rust
pub fn adaptation(&self) -> Option<AdaptationStatus>; // None without the table
pub fn matrix_in_force(&self) -> &[f32];              // the authored matrix when not adapting
```

- The force pass borrows the rule set in force if there is one, otherwise `self.rules`. The inner loop does not change.
- An update rewrites the matrix in place. It does not clone or revalidate the rule set.
- **`set_rules`:**

| Old rules | New rules | Effect |
|---|---|---|
| adapting | adapting | Keep integral, bias and reading. Clamp both to the new limit and rebuild the weights at once. |
| either | not adapting | Drop the state; the authored matrix applies. |
| not adapting | adapting | Start from bias 0, no reading. |

## 5. The rule file, in `crates/rules`

The table needs `format = 4`:

```toml
[adaptation]
clustered_fraction = [0.4, 0.6]   # the band to hold
every = 20                        # steps between readings
integral_gain = 0.06              # bias per second, per unit of error
proportional_gain = 0.1           # bias per unit of error
bias_limit = 2.0
```

- All five keys are required and unknown keys are errors.
- The band's key is the metric's name, so the file says what is held. A later metric would be a new key and a new format version.
- Add the table to `VERSIONED_TABLES`, set `FORMAT_VERSION` to 4, and have `format_of` return 4 only when the table is present. Files without it are written byte for byte as today.
- The rule file is the right place because `--rules`, library switches, saves and the runner all pass a whole `RuleSet`. It also lets milestone 9 mutate gains like any other value.

## 6. The runner

### 6.1 In every report

When the rule set has an adaptation, each run gains an `adaptation` object. Without one the key is absent and the JSON is byte-identical to today.

| Key | Meaning |
|---|---|
| `reached_at` | Step of the first of 10 consecutive in-band readings, or null |
| `held` | Share of readings after `burn_in` that are in the band; 0 if there are none |
| `in_band` | The same over all readings |
| `saturated` | Share of all readings after which the bias is at its limit; 0 when `bias_limit` is 0 |
| `bias_last`, `bias_min`, `bias_max` | The actuator |
| `trace` | Only with `--adaptation-trace`: `reading` and `bias` arrays, one entry per reading, at most 100,000 per seed |

The final rule set is `rules.adapted(bias_last)`, so the matrix is not repeated in the JSON.

### 6.2 The score

```bash
cargo run -q --release -p gameofme-runner -- controllers/hold-half.toml \
  --score-starts rules/chasers.toml,rules/drifters.toml,rules/droplets.toml,rules/frost.toml \
  --seeds 1-8 --steps 8000 --burn-in 4000
```

The positional file supplies only its `[adaptation]` table. Each start is run with that table, and again with both gains at 0 as the control. The output is a separate JSON document with `"kind": "adaptation-score"`.

- **`score`**: the mean of `in_band` over all starts and seeds. It rewards reaching the band early and staying in it.
- **`passed`**: true when, for every start and seed, `held >= 0.8`, `reached_at <= burn_in`, and the control's `held <= 0.2`.
- **Per start:** lowest `held`, mean `in_band`, latest `reached_at`, highest control `held`, highest `saturated`.

**Ranking:** a passing controller beats a failing one; among equals the higher `score` wins.

Library function, in a new module `crates/runner/src/adaptation.rs`:

```rust
pub fn score(controller: &Adaptation, starts: &[(String, RuleSet)], settings: &RunSettings)
    -> Result<ScoreReport, RunError>;
```

For orientation, the probe's whole-run shares over 6,000 steps on seeds 1-4 averaged 0.733 for (0.06, 0.1), 0.689 for (0.30, integral only) and 0.650 for (0.06, 0.4). Only the first held all four starts. The 8,000-step command will give different values.

### 6.3 The evaluator and optimiser loop

- **Optimiser:** may change only the `[adaptation]` table of `controllers/hold-half.toml`, except `clustered_fraction`. It says what it expects before each round.
- **Evaluator:** owns the command, starts, seeds and thresholds. It runs the score, returns the JSON and names the weakest start.
- **Baseline to beat:** integral gain 0.30, proportional gain 0, which failed in the probe. The probe's best (0.06, 0.1) is given to the evaluator as a reference and not to the optimiser.
- **Stop** after 6 rounds, or after two rounds in a row that improve a passing score by less than 0.01.
- **Changing the law** (`Adaptation::update`) is allowed only if tuning cannot pass. That is a separate implementer task.
- **Seeds:** tuning 1-8. Held out: **701-708**, run once at the end. A text search of the documents, rules and crates found no earlier use of 701-708.

## 7. The app

Almost nothing is required, because the core does the work and the app already passes whole rule sets.

- **Loading, `R`, `Shift+R`, library switch, save:** no change. `Shift+R` replays exactly.
- **Live nudge:** edits the authored weights and keeps the bias. The controller may then counteract the edit, which is correct but can surprise.
- **`N`:** keeps the adaptation, as it keeps conversions.
- **Panel:** one read-only block when the table is present, for example `adaptation  clustered 0.4 to 0.6` and `now 0.47   bias +0.10`, with `at limit` when saturated. The matrix shown stays the authored one, so a save matches the screen.
- The live line changes at most once per reading. That narrows the panel's documented promise that its model does not change while running; update the comment.

**Can wait:** editing gains with keys, a plot over time, and showing the matrix in force.

## 8. Definition of done and tests

**Milestone done when,** with the tuned controller, the command in 6.2 with `--seeds 701-708` reports `passed: true`: all four starts reach the band by step 4,000 and hold it for at least 80% of readings to step 8,000, while the control holds at most 20%. The starts are poor in different ways:

| Start | Clustered share without adaptation |
|---|---|
| `chasers`, `drifters` | about 0.1 |
| `frost` | 0 |
| `droplets` | about 0.96 |

Also run `rules/sample.toml` and `rules/herds.toml` once on 701-708 and report them, without a pass condition. The loop never sees these starts.

**Fast tests, written with the code:**

- `update`: sign of the response, clamping, no wind-up, zero gains, limit 0.
- Zero gains give the same particles as no adaptation.
- Same seed gives the same state and bias; grid equals all-pairs with adaptation on, including with conversions.
- Readings happen only at multiples of `every`; `sim.rules()` never changes by itself.
- Every row of the `set_rules` table.
- Rule file round trip, each error, and formats 1 to 3 written unchanged.
- Existing golden fingerprints and runner JSON unchanged.
- One closed-loop test in the runner: `drifters` at 300 particles in 876x493, band 0.3 to 0.7, gains 0.06 and 0.1, 2,000 steps, burn-in 1,000, seeds 1-4. Assert `held >= 0.8`, and control `held <= 0.2`. The probe held at least 0.98 on seeds 1-8. Its control was 0 for the narrower 0.4 to 0.6 band; for 0.3 to 0.7 it is expected, not measured. The narrower band failed for `frost` and `droplets` at this size, so do not use them here.

**For the batch verification queue:**

- The verifier agent over the whole change, and both `--ignored` library suites.
- The score on at least 64 fresh seeds; 200,000-step holds on a few seeds.
- Sensitivity to gains, `every`, particle count and world size.
- Benchmark of the step without adaptation against the previous commit.
- `cycle` and `chain` with adaptation: does a colour die out more often?
- Window check: does the bias produce visible jerks, and is the panel block readable?

## 9. Decisions

| Decision | Rejected | Why |
|---|---|---|
| Target the clustered share | Cluster count | Count rises and then falls with bias and depends on history (2.3). |
| One bias on all weights | Scale, friction, force, `r_attract` | Not monotonic, too narrow, or costly (2.2). |
| | Individual weights | 36 actuators and one reading: nothing says which to move. That is a search, which is milestone 9. |
| PI control | Integral only | In the probe it was slower or less steady at every gain tried. |
| | On/off switching | *Reasoned:* `frost` reacts like a switch, so full-strength pushes would overshoot. |
| | A derivative term, smoothing | Not needed to meet the target. |
| Loop inside `Simulation::step` | A wrapper calling `set_rules` | The runner and app would each need the wrapper, and rules and controller would travel as a pair through every signature. |
| | Loop in the app or runner | The app may hold no simulation logic, and two copies would drift apart. |
| `rules()` returns authored rules | Returning the biased rules | A nudge or save would bake the bias in, and it would then be added again. |
| Table in the rule file | A separate controller format | A second loader and flag for one small table. |
| Gains per second | Gains per reading | Changing `every` would silently change the strength. |

**Effect on later work.** Milestone 9 is helped: the controller is plain data and `score` runs in-process. Genomes are not blocked: the bias can be added to a particle's own weight when it is looked up, though the precomputed matrix would no longer be enough. Per-species radii would need a rule for the cluster link radius, a gap that already exists.

**Risk to accept.** The controller optimises a number. It may reach 0.5 with a frozen or dull picture, as `cycle` shows.

## 10. Implementation tasks

Every task also requires `cargo test`, clippy and `cargo fmt --check` clean.

1. **Core data.** `crates/sim/src/adaptation.rs`, `rules.rs`, `error.rs`, `lib.rs`. *Done:* section 4's types, validation, `update`, `with_adaptation` and `adapted` exist with unit tests; every existing `with_*` method keeps the adaptation.
2. **Core loop.** `crates/sim/src/sim.rs`, new `crates/sim/tests/adaptation.rs`. After 1. *Done:* the sim tests of section 8 pass and `golden_state.rs` passes unedited.
3. **Rule files.** `crates/rules/src/lib.rs`, new tests, `rules/README.md`. After 1; parallel with 2. *Done:* format 4 reads and writes; old formats are written unchanged. Existing tests that use `format = 4` as "unsupported" move to 5: `conversions.rs`, `energy.rs`, `rule_files.rs`, `verifier_m7_rules.rs` and `verifier_energy_files.rs` in `crates/rules/tests`, and `crates/runner/tests/cli.rs`.
4. **Runner figures.** `crates/runner/src/lib.rs`, new `adaptation.rs`, `cli.rs`, tests. After 2. *Done:* section 6.1 works, the closed-loop test passes, and JSON without adaptation is unchanged.
5. **Score command.** `crates/runner/src/adaptation.rs`, `cli.rs`, new `controllers/hold-half.toml` with the baseline gains. After 3 and 4. *Done:* the 6.2 command prints the document, tests cover `score` and `passed` on a small setting, and a bad start file gives a one-line error.
6. **App panel.** `crates/app/src/panel.rs` and app tests. After 2 and 3; parallel with 4 and 5. *Done:* the block appears only with adaptation; nudge, save and `Shift+R` are tested with an adapting rule set; the wasm check passes.
7. **Evaluator and optimiser loop.** Changes only `controllers/hold-half.toml`, plus the skill if question 5 is accepted. After 5. *Done:* a controller passes on seeds 1-8 and every round's gains and score are recorded.
8. **Close.** After 6 and 7. One held-out run on 701-708 and the two reported starts, then `CLAUDE.md`, `BACKLOG.md` (status and queue lines) and an "as built" note. *Done:* section 8's condition is met, or its failure is recorded and brought to the user without retuning on those seeds.

Tasks 5, 7 and 8 use the short scoring runs. *Estimate, not measured:* one score takes one to two minutes, because the probe did 4 starts x 4 seeds x 6,000 steps in 14 s without a control.

**Later:** an adaptive library entry, other metrics (mean speed), a time-varying target, saving the adapted rules, two controllers at once.

## 11. Questions, all settled at their defaults on 2026-12-23

1. **Is the clustered share acceptable, when the backlog's example was cluster count?** Default: yes. For count, the controller would have to know whether clusters are too few because nothing formed or because they merged. That needs a second reading and a new feasibility probe.
2. **Is 0.40 to 0.60 the right band?** Default: yes. A narrower or higher band is possible per rule file, but held less reliably on some starts (2.4), so the 0.8 threshold or the starts would have to change.
3. **What should `S` save during an adaptive run?** Default: the authored rules with the controller. Saving the adapted weights is one call to `adapted`, but such a file is not sure to reproduce the state. With the bias frozen, `frost` held as little as 0.16.
4. **Add an adaptive entry to `rules/` now?** Default: no; the file lives in `controllers/`. Yes adds a third kind of entry with its own box, tests and index section, about one more task.
5. **Which harness feature should this milestone teach?** Default: a skill with the exact scoring command, so both agents use the same yardstick. The alternative is two new agent definitions, which enforce the roles better but are more to maintain.

## 12. As built (2026-12-23)

All eight tasks of section 10 are done. Tasks 1 to 6 were each built by an implementer and read
cold by a reviewer, who found no bug in the simulation or the score. The harness log was not
connected, so this section is the record.

### 12.1 The result

`controllers/hold-half.toml` holds `every = 5`, `integral_gain = 0.15`, `proportional_gain = 0.15`,
`bias_limit = 2.0`. The command of section 6.2 with `--seeds 701-708`, run once: **passed, score
0.897**.

| Start | Lowest `held` | Mean `in_band` | Latest `reached_at` | Control's highest `held` |
|---|---|---|---|---|
| `chasers` | 0.994 | 0.975 | 175 | 0 |
| `drifters` | 0.995 | 0.913 | 300 | 0 |
| `droplets` | 1.000 | 0.875 | 1,080 | 0 |
| `frost` | 1.000 | 0.826 | 1,445 | 0 |
| `sample` (reported only) | 0.969 | 0.922 | 165 | 0 |
| `herds` (reported only) | 0.989 | 0.955 | 420 | 0 |

At `every = 5`, `reached_at` needs only 50 steps in the band. For `drifters` it catches the first
pass through the band, before the overshoot: on seeds 1-8 the last seed settled (200 steps in a
row) by step 895, not 305. For `frost` and `droplets` both rules give the same step.

### 12.2 The tuning rounds (seeds 1-8)

The optimiser was told to read only the controller file and was given the scores; the evaluator ran
the fixed command from the skill `score-controller`. Long runs are `frost` for 20,000 steps, judged
from step 4,000, and are not part of the score.

| Round | `every` | Integral, proportional | Score | Passed | `frost` lowest `held` | Long run, lowest `held` |
|---|---|---|---|---|---|---|
| 0 | 20 | 0.30, 0 | 0.700 | no | 0.025 | not run |
| 1 | 20 | 0.30, 0.30 | 0.740 | no | 0.085 | not run |
| 2 | 20 | 0.10, 0.10 | 0.860 | yes | 0.985 | 0.995 |
| 3 | 10 | 0.15, 0.15 | 0.896 | yes | 1.000 | 0.733 |
| **4** | **5** | **0.15, 0.15** | **0.897** | **yes** | **1.000** | **1.000** |
| 5 | 5 | 0.20, 0.20 | 0.908 | no | 0.744 | 0.853 |

The loop ended after round 5 by the stop rule. What it showed:

- **`frost` limits the gain.** Its response is steep and late, so a strong controller swings
  between nearly none and nearly all particles clustered, with a period near 150 steps. The mean
  reading is then 0.50, on target, while about 12% of readings are in the band.
- **Arrival time is set by the gains, not by `every`.**
- **The score cannot see late trouble.** Swings on `frost` come and go; round 3 passed and then
  left the band on one seed from step 9,110 to 18,710.
- **That a shorter `every` is steadier is suggested, not shown.** Each round's worst case is one or
  two seeds of eight.

### 12.3 Departures and additions

- `held` counts a reading exactly at `burn_in`.
- `score` refuses settings that leave fewer than 10 readings from the burn-in on, starts that are
  the same file and starts with the same `name`.
- `--adaptation-trace` has no effect on a rule set without an adaptation.
- Zero gains set during a run hold the bias reached so far; they do not remove it.
- With no particles the reading is 0, so the bias rises to its limit.
- The controller always reads with the default cluster definition, so with `--link-radius` or
  `--min-cluster` the readings and `clustered_fraction` in the report differ.
- `every` is tunable and also sets how often the score samples a run, so scores with a different
  `every` are close to comparable, not strictly so.
- A small `every` costs more: section 2.5 gives 0.2 to 0.3 ms per reading on most starts and 6 ms
  on `continents`. The app has not been timed at `every = 5`.

### 12.4 For the window check

No library entry has an adaptation. Copy the `[adaptation]` table of `controllers/hold-half.toml`
to the end of a copy of `rules/chasers.toml` or `rules/frost.toml`, set `format = 4` in the copy,
and open it with `--rules`. The questions are in the queue in `BACKLOG.md`.
