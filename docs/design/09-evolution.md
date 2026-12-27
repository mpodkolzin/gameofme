# Milestone 9 design: evolution of rule sets

Status: designed 2026-12-24 against `ed42ac9`. Approved by the user on 2026-12-25 with every default
in section 1; for question 6 that means no permission entry, since the user starts the night run.

How claims are marked: **[M]** measured for this design with a throwaway prototype, **[R]** read in the repository, **[A]** assumed or estimated.

## 0. Summary

**Recommendation: a small quality-diversity archive (MAP-Elites).** Sort rule sets into 16 cells by mean speed and clustered fraction, which are the library's own axes. Keep the best rule set in each cell. "Best" is one new metric, **group motion**: the share of all kinetic energy carried by clusters moving as wholes.

- **The obvious version fails.** With group motion as a plain fitness, evolution produced a few fast trains pressed against the speed cap. `herds` was retuned to avoid that same fault. The gates in 2.3 are therefore as important as the metric.
- **A cheap small-scale search also fails.** Figures at 300 particles do not predict those at 1,000. All selection runs at library scale.
- **The full version works in prototype, modestly.** After 192 candidates it filled 6 of 16 cells. On fresh seeds, one evolved rule set beat its library counterpart (`boil`) with every gate passed.
- **Overnight budget:** 48 candidates x 150 generations = 7,200 candidates, at most about 8 hours on 8 workers [A, from measured cost].
- **Code:** a module and a second binary in `crates/runner`. No new crate, no new dependency, no format change, no app code change.

## 1. Decisions for the user

| # | Question | Default |
|---|---|---|
| 1 | Is group motion the right thing to call "better"? It rewards groups that travel. It gives nothing to still, structureless or colour-cycling rule sets. | Yes |
| 2 | What counts as "better than the library"? Four library entries can be scored on this measure: `chasers`, `herds`, `drifters`, `boil`. | Evolved rule sets win in at least 3 of those 4 cells on held-out seeds (2.5) |
| 3 | How do winners enter `rules/`? Under today's rule, a new static box must be separated from all nine existing boxes, and most evolved winners cannot be. | A third kind of entry, `evolved-<slug>`, with its own table and test, as the dynamic entries have. Existing boxes stay untouched (section 7) |
| 4 | How many winners enter? | Up to 3, one per beaten library cell |
| 5 | How is the night run started? | You run one script in the evening. A timed start (launchd) can wrap the same script later |
| 6 | Permission: add `Bash(scripts/evolve-night.sh *)` to `.claude/settings.json`? Only you change that list. | Add it if an agent should start or resume runs |
| 7 | Run the agent arm in this milestone? It needs three agent sessions. | Yes, after the plain-code result is in |

Adding entries also means editing two hard-coded name lists in the **tests** of `crates/app` (`host.rs`, `main.rs`) [R]. App behaviour does not change, but the brief put the app out of scope, so please confirm.

## 2. The measure

### 2.1 Three ways to search

| | Fixed fitness | Novelty search | Quality-diversity archive |
|---|---|---|---|
| Result | One behaviour, many near-copies | Many different behaviours, good or not | The best found of each kind |
| Fit with a library of distinct behaviours | Poor | Partial | Direct |
| "Better than the library" | Checkable, but on one winner | No notion of better | Checkable cell by cell |
| Main risk | Converges on whatever games the formula | Rewards odd noise | Needs both axes and a quality |

The archive costs little more than a fixed fitness: 16 slots instead of one.

### 2.2 Definitions

All figures are run means per seed, at the runner's defaults (1,000 particles, 1600x900, default cluster definition).

**Two metrics must be added.** Neither exists today.

```text
For each cluster c (n members, at least `min_cluster_size`, 10 by default) with mean velocity V:
    own  = (sum of |v|^2 over its members) / n
    part = (n * |V|^2 - own) / (1 - 1/n)      expected 0 for independent, zero-mean velocities
group_motion = max(0, sum of part over clusters) / (sum of |v|^2 over ALL particles)
               0 when the denominator is 0; always in [0, 1]

at_speed_cap = share of particles with speed > 0 and speed >= 0.99 * max_speed
```

**Runs.** Standard is 2,000 steps with burn-in 1,000. Late is 8,000 steps with burn-in 7,000. These are the library's own two runs.

**Quality.** A seed's quality is the lower of its `group_motion` in the standard and late runs. A candidate's selection quality is its **lowest seed**.

**Cells** come from the standard run's means over seeds:

- Speed: [5,15), [15,30), [30,60), [60,180].
- Clustered fraction: [0.05,0.30), [0.30,0.55), [0.55,0.80), [0.80,1.00].
- Cell ids are `s0c0` to `s3c3`.
- The edges were placed away from the library entries: `drifters` is in s0c0, `chasers` in s2c0, `boil` in s2c1 and `herds` in s2c2.

### 2.3 Gates

Every seed must pass gates 1 to 4, in both runs.

| # | Gate | What it stops |
|---|---|---|
| 1 | `mean_speed` >= 5 | Frozen states, where a ratio of tiny speeds is noise |
| 2 | `mean_speed` <= 0.9 * `max_speed` and `at_speed_cap` <= 0.05 | Speed-cap jitter and capped trains |
| 3 | `clustered_fraction` >= 0.05 and `cluster_count` >= 3 | Uniform gas |
| 4 | `largest_cluster_fraction` <= 0.25 | One big clump or train |
| 5 | Std of speed across seeds <= 0.2 of the mean | Bistable rule sets |
| 6 | Late / standard within 0.8 to 1.25 for speed, and for cluster count when either is >= 5; clustered fraction moves by at most 0.10 | Slow coarsening |

- Gate 5 and the ratios of gate 6 are the library's rules 2 and 5. The clustered-fraction limit closes a gap recorded in the backlog.
- `max_speed` and `r_repel` do not evolve. Raising the first would loosen gate 2. The second sets the cluster link radius, so changing it would change the ruler.

**What can still slip through.** Travelling groups may look dull. A colour-blind river of clumps scores well. Rotation and turnover earn nothing. Only a person can judge these.

### 2.4 Evidence

The prototype is a scratch crate at `/private/tmp/claude-501/s/922230295679/scratchpad/m9/probe`, using the repository's `sim` and `rules` crates by path. That directory is temporary.

**The library on this measure** [M], seeds 1001-1004:

| Entry | Lowest-seed quality | `group_motion`, standard / late mean | Gates |
|---|---|---|---|
| `herds` | 0.331 | 0.370 / 0.386 | pass |
| `boil` | 0.238 | 0.290 / 0.278 | pass |
| `drifters` | 0.058 | 0.064 / 0.074 | pass |
| `chasers` | 0.030 | 0.036 / 0.041 | pass |
| `hot-gas` | 0 | 0 / 0 | fails gate 2 (18% of particles at the cap) |

`frost`, `droplets`, `continents` and `archipelago` fail gate 1. `cycle` and `chain` have no clusters, so they fail gate 3. These six are **not judged**, which is different from being beaten.

**Without gates 2 and 6, trains win** [M]. A search of 1,000 candidates at 300 particles was re-run at full size:

- Many of its elites showed `group_motion` above 0.9.
- Those had up to 69% of particles at the speed cap and up to 54% in one cluster.
- Random rule sets also reached 0.9, so beating the library on the raw metric proves nothing.

**Small runs are a bad proxy** [M]. Of 60 random rule sets, 14 got the same result (same cell, or both rejected) at 300 particles x 600 steps as at full size.

**The gated search at full size** [M]: 8 generations of 24, selection seeds 1-3, no recombination.

- It filled 6 cells. The sum of qualities rose from 0.32 to 1.88.
- Of 71 candidates that beat their cell in the standard run, 45 then failed the late run. The late run is essential.
- On fresh seeds 1001-1004, 3 of 6 elites passed every gate. Quality fell, for example from 0.412 to 0.327. **Three seeds flatter the winner**, hence the confirmation stage below.
- In `boil`'s cell the evolved rule set's lowest seed was 0.314, above `boil`'s mean of about 0.28.

Differences from the design:

- The prototype search used `cluster_count >= 5` and had no limit on the change in clustered fraction.
- It clamped `part` at 0 per cluster. Re-measuring the library with the clamp on the total moved its figures by at most 0.001.
- A random-search control was started and stopped for time, so **whether evolution beats random sampling is not known**. Section 6 tests it.

### 2.5 "Better than the library" as a checkable claim

| Stage | Seeds | Purpose |
|---|---|---|
| Selection | 1-3 | Used by the search. The library was tuned on 1-8, so neither side gains |
| Confirmation | 5001-5016 | Weeds out lucky elites. Up to three past elites per cell are tried, best first |
| Arm comparison | 6101-6108 | Section 6 only |
| Held-out | 6001-6016 | Run **once** |
| Batch verification | 7001-7064 | Later, by the verifier |

I found no earlier use of the 5001, 6001, 6101 or 7001 ranges. The prototype spent 901-904 and 1001-1004.

**A win in a library entry's cell** needs all of these on the held-out seeds:

- The evolved rule set passes every gate.
- It lands in the same cell as the entry.
- Its **lowest** seed quality is above the entry's **mean** seed quality.

The library entries are run on every seed and for both lengths with no early exit, and their mean
quality and cell are taken whether or not they pass the gates. An entry that fails a gate on a
held-out seed therefore still sets the bar; the failure is reported beside it. "The same cell as the
entry" means the cell named for it in 2.2, so an entry that drifts out of its cell, or into none,
does not move the target; its held-out cell is reported. (Settled on
2026-12-25, after the review of tasks 3 and 4 and before any held-out run.)

**Milestone done when:**

- The night run finished unattended.
- There are wins in at least 3 of the 4 cells.
- At least one winner is in `rules/` with its box and index section.

If fewer than 3 cells are won, record that and bring it to the user. Do not search again and re-test on the same held-out seeds.

The sum of qualities over all cells is reported but is not the claim. An archive wins it just by filling cells the library never tried.

## 3. The genome

**Evolves in version 1:**

| Part | Range |
|---|---|
| Matrix, 3 to 6 colours (count fixed at birth) | [-1, 1], in steps of 0.01 |
| `friction` | 0.5 to 8 |
| `force_strength` | 25 to 200 |
| `r_peak` | 25 to 120, at most `r_attract` |
| `r_attract` | `r_peak` to 120 (bounds the cost of a step) |

**Fixed:** `r_repel` 25, `max_speed` 200, no conversions, energy or adaptation. Those tables change colours or weights during a run, and this measure cannot judge them.

The genome **is** a `RuleSet`. There is no second representation.

- **Founder** (all of generation 1, then 10% of each generation): random colour count, random matrix, friction drawn at random, other parameters at their defaults.
- **Mutation:** a parent chosen uniformly from the occupied cells. Each weight changes with probability max(0.15, 3 / number of weights), by a bell-shaped step of 0.25. Each parameter changes with probability 0.3.
- **Recombination** (20% of children, when a second parent with the same colour count exists): each matrix **row** comes whole from one parent, parameters likewise, then mutation. A row is how one colour behaves, so it is the natural unit.
- **Order of the radii:** when `r_peak` and `r_attract` cross, the one that was mutated gives way; if
  both were, or after recombination, a fair draw picks which. Always raising `r_attract` drifted
  towards longer range (review, 2026-12-25).
- **Always valid:** clamp, round, then restore the order of the radii. Build with `RuleSet::new`. A refusal is a bug, and a property test covers it.
- The bell shape is a sum of 12 uniform draws, so no `exp` or `ln` is needed.

**Known weakness:** colour labels are arbitrary, so rows from unrelated parents often do not fit together. The rate is therefore low and the outcome is recorded per operator.

**Next release.** Per-particle genomes there start as matrix rows, the same unit as here. Nothing in this design obstructs that. The prerequisites listed in design 07, section 13.6, remain open.

## 4. Where the code lives

| Place | Addition |
|---|---|
| `crates/sim/src/metrics.rs` | `GroupMetrics` and `measure_groups` |
| `crates/runner/src/lib.rs`, `cli.rs` | `RunSettings::group_metrics` (default off), `SeedRun::groups`, flag `--group-metrics` |
| `crates/runner/src/evolution/` | `measure`, `genome`, `archive`, `store`, `cli` |
| `crates/runner/src/bin/gameofme-evolve.rs` | Thin binary |

```rust
// crates/sim: a new function, so `Metrics` and `measure` do not change
pub struct GroupMetrics { pub group_motion: f64, pub at_speed_cap: f64 }
pub fn measure_groups<N: NeighbourSearch>(sim: &Simulation<N>, config: &MetricsConfig) -> GroupMetrics;

// evolution::measure
pub const MEASURE_VERSION: u32 = 1;
pub struct Cell { pub speed: u8, pub clustered: u8 }
pub struct SeedFigures { pub seed: u64, pub standard: Window, pub late: Option<Window> }
pub struct Judged { pub cell: Cell, pub lowest: f64, pub mean: f64 }
pub fn judge(seeds: &[SeedFigures], max_speed: f32) -> Result<Judged, Gate>;   // pure

// evolution::genome: pure functions of their arguments
pub fn founder(rng: &mut Rng) -> RuleSet;
pub fn mutate(parent: &RuleSet, rng: &mut Rng) -> RuleSet;
pub fn recombine(a: &RuleSet, b: &RuleSet, rng: &mut Rng) -> Option<RuleSet>; // None: colour counts differ

// evolution::archive
pub enum Strategy { Evolve, Random, External }
pub fn propose(archive: &Archive, strategy: Strategy, seed: u64, generation: u32, size: usize) -> Vec<Candidate>;
pub fn evaluate(candidates: Vec<Candidate>, archive: &Archive, jobs: usize) -> Result<Vec<Evaluated>, RunError>;
impl Archive { pub fn insert(&mut self, evaluated: &Evaluated) -> Outcome; }
```

**Dependency rule:** unchanged. The runner already has `serde` and `serde_json`.

- **Rejected: a new `crates/evolve`.** It would need `serde`, so it would widen the dependency rule for little gain.
- **Rejected: more flags on `gameofme-run`.** That tool is one command, one file, one JSON document. Evolution has subcommands and writes a directory.
- **Detail that matters:** with two binaries, `cargo run -p gameofme-runner` becomes ambiguous. Set `default-run = "gameofme-run"` so that existing commands keep working. The present permission pattern also covers `--bin gameofme-evolve`.

**Boxes as data.** The backlog says boxes must become data before milestone 9 scores against them. This design scores against metrics, not boxes, so that move is not needed and is left out.

## 5. Running unattended

### 5.1 One generation

Stages are ordered by cost, so bad candidates leave early:

1. Standard run on seed 1. Apply the per-seed gates.
2. Standard run on seeds 2 and 3. Assign the cell. Stop if it does not beat the cell's elite.
3. Late run on seed 1. Stop if a gate fails or it can no longer win.
4. Late run on seeds 2 and 3. Final judgement.

Each stage is a list of (candidate, seed) jobs taken by the worker threads. Each job calls `run()` with one seed and `jobs = 1`.

### 5.2 Determinism

- Each candidate's `Rng` is derived from (run seed, generation, index), so no generator state is carried between generations.
- Every candidate is compared with the archive as it stood at the **start** of the generation. Results are then inserted in index order, and a tie keeps the incumbent. A candidate whose lowest
  quality is 0 never enters, even into an empty cell.
- Result files contain no times and no job count. Progress and timing go to stderr.
- The existing limit stays: identical results are promised for the same build on the same machine only.

### 5.3 Files

```text
evolution-runs/<name>/            git-ignored
  manifest.json                   seed, strategy, sizes, MEASURE_VERSION, build fingerprint
  generations/0001.json ...       every candidate: rule text, parents, operator, figures, outcome
  confirm.json  elites/<cell>.toml  comparison.json  holdout.json
```

- **The generation files are the checkpoint.** `resume` replays them to rebuild the archive, so no separate state can disagree with them.
- **Nothing is overwritten.** Each file is written to a temporary name, synced, then hard-linked to its final name, which fails if that name exists. `start` refuses an existing directory. `holdout` refuses to run twice.
- **Build fingerprint:** `start` runs a small fixed simulation and stores a hash of the result. `resume` repeats it and refuses if it differs, so two builds never mix in one run.

| Event | What is lost |
|---|---|
| Crash, power loss, kill | The generation in progress, about 2 to 4 minutes [A] |
| Full disk | The same. The program exits with one error line, and `resume` continues once there is space |
| Two processes on one directory | Nothing. The second fails on the existing file |

Expected size is a few tens of MB per night [A].

### 5.4 Commands

```text
gameofme-evolve start DIR --seed N --generations G --population P [--strategy evolve|random|external] [--jobs N] [--max-hours H]
gameofme-evolve resume DIR --generations G [--jobs N] [--max-hours H]
gameofme-evolve step DIR --proposals PDIR      one generation from rule files; external runs only
gameofme-evolve show DIR                       archive and last outcomes as JSON
gameofme-evolve confirm DIR                    seeds 5001-5016; writes elites/
gameofme-evolve compare DIR DIR ...            seeds 6101-6108; section 6
gameofme-evolve holdout DIR --run ID [--below-bar]   seeds 6001-6016, with the four library entries; once
```

Exit codes: 0 done (for `start` and `resume`, the generation target is reached), 1 failure, 2 bad
command line, 3 stopped by `--max-hours` with generations still to make.

Rules added on 2026-12-25 after the review of tasks 5 and 6:

- **`holdout` runs once ever, not once per directory.** Before it simulates, it stores a marker
  outside the run directory that names the run and the hash of its plan. Any other run or plan is
  then refused; the same plan may be repeated, so a crash is not fatal. The marker is
  `evolution-runs/holdout-6001-6016.json` in the repository the binary was built from. It is
  git-ignored, so `git clean -x` or a second clone would lose it: this stops accidents, not intent. It also needs the run's id
  as an explicit argument, and refuses library entries whose text differs from the pinned one.
- **`holdout` refuses when fewer than 3 target cells have a confirmed rule set,** because the bar of
  3 wins is then out of reach. `--below-bar` overrides this, on the user's word. `confirm`
  prints how many target cells have one.
- **If a rule set panics on every repeat of `holdout`,** nothing has been shown, so the user may
  delete the marker by hand after the bug is fixed. The error message says so.
- **`confirm` checks again before it stores** that the run gained no generation while it ran.
- **A judged run is closed.** `resume` adds no generation once `confirm.json` or a holdout file
  exists. The night script runs `confirm` only when the generation target is reached.
- **A simulation that panics rejects its candidate** with a verdict of its own and a loud message,
  and the search goes on; otherwise every resume would meet the same candidate and stop again. A
  generation in which every candidate panics stops the run. In `confirm` and `holdout` a panic
  still stops the command.
- **`compare` gives a verdict only for the comparison of section 6:** 3 runs per arm, 10 generations
  of 24, the same run seeds in every arm. Anything else gets scores without a winner.

`--max-hours` is checked between generations. It changes where a run stops, never what it computes.

**`scripts/evolve-night.sh NAME`** builds, copies the binary into the run directory, and starts or resumes under `caffeinate -i`. It then runs `confirm`, but never `holdout`. Copying the binary means that work in the tree cannot change a run between resumes. (Found in task 5: `start` refuses an existing directory, so the copy is made after it; and `caffeinate -i` does not keep a MacBook awake with the lid closed, so the lid must stay open.) The script is the milestone's harness feature.

A cloud-scheduled agent is not suitable: it would run on another machine, and results would not match.

### 5.5 Cost

Measured on this 10-core M1 Pro, with other load present:

| Item | Cost |
|---|---|
| Standard run, one seed | 2 to 3 core-seconds typical, up to 11.5 seen (20 for `continents`) |
| Late run, one seed | 9 to 14 for the library's moving entries, about 22 for dense failures |
| One candidate, all stages, prototype | 25 core-seconds on average, 73% of it in late runs |

Running the late stage on seed 1 first should bring the average to between 15 and 25 [A].

- **Night run:** 48 x 150 = 7,200 candidates, at most 180,000 core-seconds. On 8 workers at 80% use that is about 5 to 8 hours [A]. `confirm` adds up to about 35 minutes and `holdout` about 12.
- **Measured in task 5** (2026-12-25, population 48, 8 workers, two generations): 186 s and 160 s per generation, 24 core-seconds per candidate, 23% and 7% idle. At that rate the night run takes about 6.5 to 8 hours. The trial of task 7 (seed 2, 3 generations, killed in the second and resumed) took 198, 136 and 124 s, and `confirm` 7 minutes for 8 cells.
- After 5 generations, compare the real rate with this table and adjust `--generations`.
- **Rejected: screening at 300 particles.** See 2.4. One full-size seed is the cheap screen.

## 6. Plain code against an agent

Three strategies share one evaluator, one archive and one budget. They differ only in who writes the candidates.

| Arm | Candidates from |
|---|---|
| `random` | Founders only. The control: does selection matter at all? |
| `evolve` | Section 3 |
| `external` | An agent |

**Budget:** 240 candidates per run, as 10 generations of 24, with 3 runs per arm. Generation 1 is the same random founders for all arms with the same run seed. The night run is separate, because an agent cannot reasonably write 7,200 files. Computing cost is about 11 to 17 minutes per run [A].

**The agent's interface** is files in, scores out:

1. `show DIR` gives the archive and the reasons for each rejection.
2. The agent writes up to 24 rule files to a proposals directory, with one sentence each on what it expects.
3. `step DIR --proposals PDIR` scores them and records the generation.

An invalid file, a gene outside section 3's ranges or a missing file uses up its place in the budget. More than 24 files are refused, and so is a directory without one regular `*.toml` file; neither uses up anything.

**Rules for the agent,** held in a new skill `evolution-agent-arm`: do not run the simulator in any other way, do not read `rules/`, other runs or this document's figures, and do not name seeds. These are instructions and are not enforced, so the transcript must be checked. Each of the three runs uses a fresh session.

**Score of a run:** `compare` re-runs its final elites on seeds 6101-6108. It adds up the mean quality of those that pass every gate, counting only the best per cell.

**An arm wins** when its worst run beats the other arm's best run. With 3 runs each, that has a 1 in 20 chance of happening by luck. Anything else is reported as "no difference shown". Also report compute used, which cells each arm filled, and how many places each run lost to unusable proposals.

## 7. Getting winners into the library

**The obstacle** [R, derived from the nine boxes]. A new static box must be separated from every existing one. For moving rule sets that leaves two usable regions: speed up to about 16.6 with clustered fraction from 0.35, or speed from 97.5 with clustered fraction from 0.60. A rule set that beats `herds` at being `herds` fits in neither.

| Option | Verdict |
|---|---|
| Accept only winners from the two free regions | Rejects the rule sets the milestone is about |
| Add a group-motion range to existing boxes | Changes existing boxes, which is out of scope |
| **A third kind of entry with its own table** | **Recommended.** Dynamic boxes are already not compared with static ones |

**The new kind:**

- **File:** `rules/evolved-<slug>.toml`, format 1. The prefix tells the tests which table owns it.
- **Box:** a row in `EVOLVED` in a new `crates/runner/tests/evolved_library.rs`, with ranges on speed, clustered fraction and cluster count, and a **floor on `group_motion`** above the beaten entry's held-out mean. Set it from the confirmation figures, before `holdout`.
- **Distinctness:** no two evolved entries share a cell. Each row names the library entry it beats.
- **Tests:** fast checks on the table and files. One ignored full-size test covers the standard, late and held-out runs.
- **Index:** a `## evolved-<slug>` section in `rules/LIBRARY.md` with the run name, seed, generation, candidate, lineage, box, figures and what to look for. Descriptions say only what was measured.
- **Edits outside the new files:** the table check in `rule_library.rs` must accept the prefix, `golden_state.rs` needs a row per entry, and the two app test lists change.

**Needs a person at the window:**

- Do the groups visibly travel?
- Is each one different from, and at least as interesting as, the entry it beats? If not, the measure is wrong, and that is a finding.
- Does the picture stay alive for several minutes?

## 8. Risks

- **The measure may reward dull motion.** This is the largest risk, and only the window check settles it. Look at the confirmed elites before writing library entries.
- **3 of 4 cells may be out of reach.** The prototype won one, and nothing had reached `herds`' cell after 192 candidates.
- **Rare late failures.** `herds` once passed 16 seeds and failed on about 1 in 25. Sixteen held-out seeds cannot rule that out, so 64 more are in the queue.
- **Edge-hugging.** Elites close to a gate fail on new seeds. Confirmation removes them, and some cells may end empty.
- **One lineage may take over.** All six prototype elites had 5 colours. Founders in every generation work against this.

**Left out:** evolving conversions, energy or adaptation; changing the colour count by mutation; a third axis such as colour segregation (the natural next one); self-tuning mutation rates; running on several machines; a plot of progress.

## 9. Implementation tasks

Every task also needs `cargo test`, clippy and `cargo fmt --check` clean. No task depends on a slow check.

1. **Group metrics in the core.** Files: `crates/sim/src/metrics.rs`, `lib.rs`.
   - Tests: a rigid moving cluster gives 1; a still or spinning one gives 0; no clusters and no particles give 0; the value stays in [0, 1] on evolved states; the cap share is right on hand-made states.
   - *Done:* the tests pass, and `Metrics` and `golden_state.rs` are unchanged.
2. **Group metrics in the runner.** Files: `crates/runner/src/lib.rs`, `cli.rs`, tests. After 1.
   - *Done:* `--group-metrics` adds a `groups` object per run, and JSON without the flag is byte-identical. Test literals of `SeedRun` gain one field.
3. **Measure and genome.** Files: `crates/runner/src/evolution/{mod,measure,genome}.rs`. After 2.
   - Tests: each gate and cell edge from made-up figures on both sides; 10,000 founders, mutants and recombinants are valid, in range, and survive `parse(to_toml(..))`.
   - *Done:* the tests pass and nothing in these modules touches a file.
4. **Archive and generation loop.** File: `evolution/archive.rs`. After 3.
   - Tests at a tiny scale (injected run lengths and particle count): the same result with 1 and 4 jobs; ties keep the incumbent; each early exit happens; the `random` strategy ignores the archive.
   - *Done:* the tests pass in a few seconds.
5. **Store and command line.** Files: `evolution/store.rs`, `evolution/cli.rs`, `src/bin/gameofme-evolve.rs`, `crates/runner/Cargo.toml`, `.gitignore`. After 4. Covers `start`, `resume`, `show`.
   - Tests: stop and resume gives the same bytes as one run; an existing file is never replaced; a leftover temporary file is ignored; a changed fingerprint or measure version is refused.
   - *Done:* the tests pass and the documented `cargo run -p gameofme-runner -- ...` command still works.
6. **Confirm, holdout and compare.** Files: `evolution/judge.rs`, `cli.rs`. After 5.
   - Tests: win logic on made-up figures; fallback to the next elite; `holdout` refuses a second run.
   - *Done:* all three work on a tiny run in a temporary directory.
7. **Night script and trial.** File: `scripts/evolve-night.sh`; a short section in `CLAUDE.md`. After 6.
   - *Done:* a 3-generation run is killed once, resumes and finishes; the measured rate is reported next to 5.5.
8. **The night run.** Started by the user or the main session. After 7.
   - *Done:* the run reached its generation or hour limit and `confirm.json` exists. The user looks at the confirmed elites.
9. **Evolved entries.** Files: `rules/evolved-*.toml`, `evolved_library.rs`, `rule_library.rs` (prefix only), `golden_state.rs`, `rules/LIBRARY.md`, `rules/README.md`, app test lists. After 8.
   - Boxes are fixed first. Then `holdout` runs once.
   - *Done:* fast tests pass, the held-out result is recorded whatever it is, and only winners are in `rules/`.
10. **External strategy and agent skill.** Files: `evolution/cli.rs` (`step`), `.claude/skills/evolution-agent-arm/SKILL.md`. After 6, independent of 8 and 9.
    - Tests: invalid, out-of-range, missing and surplus proposals.
    - *Done:* a hand-written proposal round is scored and recorded.
11. **The comparison.** Three runs per arm, then `compare`. After 10.
    - *Done:* the table of nine scores and the verdict by section 6's rule are in this document.
12. **Close.** "As built" section here, `CLAUDE.md`, `BACKLOG.md`, queue lines.

A reviewer reads the diff after tasks 2, 4, 6 and 10.

## 10. Lines for the batch verification queue

- Milestone 9, evolved entries: standard and late runs on seeds 7001-7064, and 200,000 steps on a few seeds. Does a train ever form?
- Milestone 9, evolved entries: weight nudges of 0.05, and the ignored test in `evolved_library.rs`.
- Milestone 9, determinism: the same run with `--jobs` 1, 3 and 8, and killed at random moments, compared byte for byte.
- Milestone 9, storage: a full disk and a read-only directory during a run.
- Milestone 9, measure: recompute `group_motion` independently for the library, and try to build a rule set by hand that games the gates.
- Milestone 9, regression: runner JSON for every file in `rules/` against a build of `ed42ac9`, and both existing full-size library suites.
- Milestone 9, window: each evolved entry beside the entry it beats, with the questions of section 7.
