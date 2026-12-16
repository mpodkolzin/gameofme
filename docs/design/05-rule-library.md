# Milestone 5 design: the rule library

Status: built, verified and reviewed as of 2026-12-15; a person has not yet looked at the nine entries in the window, and the milestone stays open until one has. Results and the amendments made while building are in section 8, and sections 2.2 and 2.7 carry amendment notes. Designed by the architect on 2026-12-12 against commit `0258800`; saved by the orchestrator from the architect's report.

Every number below is marked **measured** (with its command) or **assumed**. Measurements were taken on this machine with the release runner, on hand-made rule sets kept in the session scratchpad, not in the repository.

## 0. Summary

- **Each entry owns a "box".** A box is a set of ranges on three existing metrics: mean speed, clustered fraction and cluster count. This design fixes the boxes before the designers start.
- **Stable** means every seed's run stays inside the entry's box: early and late in the run, and on seeds the designer never tuned on.
- **Distinct** means the boxes are pairwise separated, so distinctness holds by construction and no designer needs to see another's file.
- **No core change, no JSON schema change, no new file format, no new binary.** The only new code is one test file.
- **Two behaviours cannot be certified with the present metrics:** colour segregation and oscillation. They are recorded as gaps for a later milestone. One designer probes oscillation without counting toward the eight.
- **Three things need the user before the fan-out** (section 6): a permission entry for the runner, committing the two modified files, and how many designers run at once.

## 1. What the measurements showed

Settings unless stated: runner defaults (1,000 particles, 1600x900, 2,000 steps, burn-in 1,000, 11 samples), default cluster definition. Command: `gameofme-run FILE --seeds 1-8`. "Late" adds `--steps 8000 --burn-in 7000`. Ranges are `summary.<metric>.min` to `.max`, the lowest and highest per-seed run mean. All figures in this table are measured.

| Scratch rule set (6 colours unless stated) | Speed | Clustered fraction | Clusters | Late run |
|---|---|---|---|---|
| all weights -1 | 0.29 to 0.75 | 0 | 0 | speed 0.00 to 0.18 |
| all weights +1 | 0.00 to 0.01 | 0.96 to 0.98 | 38 to 46 | identical cluster figures |
| all +1, `r_peak` 100, `r_attract` 250 | 0.03 to 0.04 | 1.00 | 5 to 8 | identical |
| pairs: colours 2k and 2k+1 attract (0.9), self 0.5, others -0.7 | 0.60 to 1.52 | 0.45 to 0.56 | 34 to 43 | speed 0.02 to 0.11, clustered 0.51 to 0.63 |
| cycle: self 0.3, next 0.8, previous -0.6, others 0 | 32.9 to 36.9 | 0.10 to 0.17 | 7 to 12 | 32.0 to 36.7, 0.11 to 0.17 |
| the same cycle, friction 8 | 9.6 to 10.4 | 0.09 to 0.15 | 6 to 10 | 10.4 to 11.8, 0.11 to 0.20 |
| chain: self 0.1, next 0.6, others 0 | 36.1 to 48.2 | 0.73 to 0.79 | 17 to 21 | 31.7 to 42.1, 0.70 to 0.76 |
| chain, 3 colours | 10.7 to 14.0 | 0.95 to 0.98 | 31 to 37 | **18.5 to 29.2**, clusters 21 to 26 |
| friction 0.3, zero diagonal, +1 to the next three colours, -1 to the previous two | 120 to 124 | 0.00 to 0.01 | 0 to 1 | 118 to 124, clustered up to 0.05 |
| 3-colour cycle, self 0.9, next 0.9, previous -0.9, friction 0.5 | 153 to 182 | 0.93 to 0.95 | 6 to 10 | 136 to 171, **clusters 2 to 4** |
| 2 colours `[[0.2, 1.0], [-1.0, 0.8]]` (seeds 1-5) | **12 to 90** | 0.87 to 0.91 | 14 to 26 | not run |
| `rules/sample.toml` (seeds 1-5) | 8.5 to 20.2 | 0.69 to 0.81 | 25 to 32 | not run |
| spawn alone (`--steps 0`) | 0 | 0 | 0 | |

What follows from it:

- **The present metrics separate many regimes.** Speed spans four orders of magnitude and clustered fraction spans 0 to 1, nearly independently of each other.
- **Seed spread is small for a well-behaved rule set.** The standard deviation of speed across seeds is 1% to 13% of the mean for the eleven steady rule sets (measured). The bistable 2-colour set has 65% and `sample.toml` has 27% (measured). A limit of 20% separates the two groups.
- **Held-out seeds agree.** Thirteen rule sets re-run on seeds 101-108 gave the same figures within seed spread (measured; for example chain: speed 39.3 against 39.2, clustered 0.762 against 0.756).
- **Drift in time is the real risk.** Moving clusters collide and merge, so a moving, clustered rule set keeps coarsening after step 2,000 (bold cells above). "At rest" speeds of about 0.5 at step 2,000 are transients. A stability rule that looks at one window would pass rule sets that are still changing.
- **Cost.** Eight seeds at defaults take 3.4 s per rule set for sparse states and about 11 s for dense or long-reach ones. Late runs cost four times that (measured: 13 rule sets in 43.6 s; 10 dense ones in 111 s; 5 dense late runs in 240 s).

## 2. The design

### 2.1 Run settings

Three named runs. All use the runner defaults for everything not listed, and the default cluster definition; `--link-radius` and `--min-cluster` are never overridden for a library figure.

| Name | Flags | Who runs it |
|---|---|---|
| standard | `--seeds 1-8` | designer, test, verifier |
| late | `--seeds 1-8 --steps 8000 --burn-in 7000` | designer, test, verifier |
| held-out | `--seeds 101-108` | test and verifier only; designers never run these seeds |

Eight seeds instead of five costs little and makes min and max less lucky (assumed sufficient; the held-out run is the check on that).

### 2.2 "Stable across seeds"

An entry is stable when all of these hold. Each is read straight from the JSON.

1. **In the box.** In the standard, late and held-out runs, for each metric the box bounds: `summary.<metric>.min >= lo` and `summary.<metric>.max <= hi`. Every seed's run mean is inside.
2. **Speed spread.** In each of the three runs: `summary.mean_speed.std <= 0.2 * summary.mean_speed.mean`, or `summary.mean_speed.max <= 3` (at rest, where the ratio is meaningless).
3. **Not the speed cap.** `summary.mean_speed.max <= 0.9 * max_speed` of the file, so the figure measures the rules and not the clamp. The fast 3-colour cycle ran at up to 182 against a cap of 200 (measured), so this is a live risk for the fast targets.
4. **Structure is made by the rules.** The spawn run (`--seeds 1-8 --steps 0`) has `summary.clustered_fraction.max <= 0.05`. This stops a large `r_repel` from inflating the default link radius until the spawn itself reads as clustered. Measured spawn value at default radii: 0.

**Amendment (implementation, 2026-12-12).** Two changes, both in `crates/runner/tests/rule_library.rs`, whose header states them:

5. **No drift between the standard and the late run.** Using `summary.<metric>.mean` of the two runs: when either run's `mean_speed.mean` is above 3 (the at-rest speed of rule 2), the late value divided by the standard value is within 1/1.25 to 1.25 inclusive; when either run's `cluster_count.mean` is at least 5, the same holds for the cluster count. Below those floors the ratio is not taken. The reason: rule 1 looks at two windows, and a wide box hides steady drift between them. `crawlers` met its box in both runs while its mean speed rose 1.65 times and its cluster count fell to 0.72 of its value; it had left the box by step 20,000 (section 8.1).

- **Rule 3 is checked on the held-out run as well** as on the standard and late runs, so every stepped run answers to rules 1, 2 and 3 and the spawn run to rule 4 alone.

What rule 5 does not cover: `clustered_fraction` has no ratio, and no count ratio is taken below 5 clusters, so a `continents` variant that coarsened from 4 bodies to 2 would pass every rule (section 8.4).

### 2.3 "Distinct"

Two boxes are distinct when they are separated on at least one metric by at least:

| Metric | Required separation | Measured seed range it rests on |
|---|---|---|
| `mean_speed` | upper bound of one times 1.5 <= lower bound of the other | widest: 36 to 48 (ratio 1.33) |
| `clustered_fraction` | gap of 0.10 | widest: 0.30 to 0.44 |
| `cluster_count` | upper bound of one times 2 <= lower bound of the other | widest: 21 to 31 (ratio 1.5) |

The boxes in section 2.5 satisfy this pairwise, and a test checks it. An entry that is stable in its box is therefore distinct from every other entry, without ever comparing two rule files.

### 2.4 Are the present metrics enough?

Yes for eight entries; no for two behaviours worth having.

- **Used in boxes:** `mean_speed`, `clustered_fraction`, `cluster_count`.
- **Recorded, not used in boxes:** `mean_kinetic_energy` (carries the same information as speed), `largest_cluster_fraction`, `mean_cluster_size`, the histogram.
- **Invisible: colour segregation.** Single-colour islands (self 0.8, others -0.3, long reach) measured clustered 0.80 to 0.88 with 51 to 61 clusters, the same region as mixed clumps. Missing metric: the share of a particle's linked neighbours that have its own colour, compared with one over the colour count. It is a single-state metric and belongs in `crates/sim/src/metrics.rs`.
- **Invisible: oscillation.** The per-run `std` over 11 samples cannot tell an oscillation from noise or drift. Seven attempts gave a speed `std / mean` of at most 0.25, against 0.02 to 0.14 for plainly steady sets (measured). Missing: the time series in `Report` (already a milestone 4 leftover) and a period or autocorrelation figure computed from it.
- **Invisible: direction and shape.** Chasing against jitter, chains against blobs. Missing metric: alignment of a particle's velocity with its neighbours'.

**Recommendation: add none of these in milestone 5.** Eight distinct entries are reachable without them, and a metric is better designed once the library shows which confusions actually occur. Record all three as gaps in `BACKLOG.md`. Segregation is the natural first addition, for milestone 7, which must show "behaviour no static rule set shows" and will need finer measures anyway.

### 2.5 Target behaviours and their boxes

`S` is `mean_speed`, `C` is `clustered_fraction`, `N` is `cluster_count`. A dash means unbounded. Boxes are assumed, placed around the measured rows of section 1. "Evidence" is how close my scratch attempt came.

| # | Slug | Behaviour in one sentence | S | C | N | Evidence | Person should look for |
|---|---|---|---|---|---|---|---|
| 1 | `frost` | Everything repels: particles spread evenly and stop. | <= 3 | <= 0.02 | - | in box, both runs | a glance: even spacing, no motion |
| 2 | `droplets` | Many small mixed clumps that form and freeze. | <= 3 | >= 0.85 | >= 25 | in box, both runs | a glance |
| 3 | `continents` | A few large bodies that hold nearly every particle. | <= 3 | >= 0.90 | <= 10 | in box, both runs | yes: how colours arrange inside a body |
| 4 | `archipelago` | Part condensed into small groups, the rest scattered, at rest. | <= 3 | 0.30 to 0.65 | - | in box, both runs | yes: which colours group |
| 5 | `hot-gas` | Fast disordered motion with no lasting structure. | >= 100 | <= 0.10 | - | in box, both runs | a glance |
| 6 | `chasers` | Colours pursue each other in loose, short-lived groups. | 25 to 65 | <= 0.25 | - | in box, both runs | yes: is it pursuit or jitter |
| 7 | `herds` | Cohesive groups that travel together. | 25 to 65 | >= 0.60 | - | in box, both runs | yes: chain or blob shapes |
| 8 | `comets` | Compact bodies moving fast. | >= 100 | >= 0.80 | - | in box, but near the speed cap | yes: bodies travelling or vibrating in place |
| 9 | `drifters` | Slow, loose pursuit: `chasers` in slow motion. | 5 to 16 | <= 0.25 | - | in box, both runs | yes |
| 10 | `crawlers` | Nearly everything in clumps that creep. | 5 to 16 | >= 0.85 | - | standard in box, late run failed (speed 18.5 to 29) | yes |
| 11 | `boil` | Half the particles in groups that keep forming and breaking. | >= 25 | 0.35 to 0.50 | - | not reached: 0.25 to 0.30, and a drifting 0.42 to 0.64 | yes |
| 12 | `pulse` | Probe: a rule set whose speed or clustering swings in time. | none | none | none | not found | yes; this is the main evidence |

- Targets 1 to 9 have a scratch rule set that meets the box, so nine designers are likely to succeed. 10 and 11 are spares with real risk. 12 is exploratory.
- `pulse` has no box and cannot count toward the eight. Its designer returns a candidate file and a report on what would be needed to measure it. The file is merged only if the user says so (section 6).
- `frost` is the control entry: the same reading as the spawn, reached by dynamics. It earns its place as the baseline every other entry is compared with.
- Constraints on every file (assumed): 2 to 6 colours; `r_attract <= 300` (a third of the world height, beyond which the grid degrades to all pairs); `name` equal to the slug.

### 2.6 Layout and conventions

- **Files:** `rules/<slug>.toml`, lower case with hyphens, slug fixed by the table above. `name` is the slug. `rules/sample.toml` stays as the format sample and is not an entry: its speed spread is 27% (measured), so it fails rule 2.
- **`description`:** two to four lines. What the eye should see, then the mechanism in the matrix ("each colour is drawn to the next and ignores the rest"). No metric values: they go stale and the description cannot be tested.
- **Index:** `rules/LIBRARY.md`, written by the implementer after the merge. Per entry: slug, behaviour sentence, box, a table of measured figures for the three runs, whether a person has looked, and what to look for. A header states the commit, date and machine, and that figures reproduce only for the same build and machine.
- **Keeping it honest:** the box is the tested claim; the figures are a dated snapshot. The test prints the figure rows as Markdown, so the index is pasted, not transcribed.
- **Where boxes live:** a table in the test file. See the rejected alternatives.

### 2.7 The test file (`crates/runner/tests/rule_library.rs`, new)

It uses `gameofme_rules::load`, `gameofme_runner::{run, RunSettings}` in-process, and nothing new in any library.

```rust
struct Target { slug: &'static str, speed: (f64, f64), clustered: (f64, f64), clusters: (f64, f64) }
const TARGETS: &[Target] = &[ /* the merged entries, bounds from section 2.5; f64::INFINITY for a dash */ ];
```

Always run (fast):

- `every_rule_file_loads_and_is_named_after_its_file`: every `rules/*.toml` loads, `name` equals the file stem, the description is not empty, colours are 2 to 6 for entries, `r_attract <= 300`, and `parse(to_toml(file))` equals the file.
- `the_directory_and_the_table_agree`: the file stems equal the slugs in `TARGETS` plus `sample`.
- `there_are_at_least_eight_entries`.
- `boxes_are_pairwise_distinct`: the rule of section 2.3, on the table alone.
- `the_index_lists_exactly_the_entries`: `rules/LIBRARY.md` has a `## <slug>` heading for each entry and no other `## ` heading that names a rule file.

Ignored by default (1 to 5 minutes; measured cost in section 1):

- `entries_stay_in_their_boxes`: for each entry, the spawn, standard and late runs, checking rules 1 to 4 of section 2.2. It collects every failure before panicking, and prints one Markdown row per entry and run.
- `entries_stay_in_their_boxes_on_held_out_seeds`: the held-out run, rules 1 and 2.

Command: `cargo test --release -p gameofme-runner --test rule_library -- --ignored --nocapture`. It is already covered by the `cargo test *` permission.

**Amendment (implementation and verification, 2026-12-12 to 2026-12-15).** The file as built differs from the list above:

- `entries_stay_in_their_boxes` also checks rule 5 between its standard and late runs and prints a second table of the two ratios.
- `entries_stay_in_their_boxes_on_held_out_seeds` checks rules 1, 2 and 3, not 1 and 2.
- A third ignored test, `herds_stays_in_its_box_in_the_late_run_on_unseen_seeds`, runs `herds` on seeds 401-408 with the late settings against its row of `TARGETS`. Those seeds are where the first `herds` file broke its speed ceiling (section 8.2).
- Rules 1 to 4 are functions of figures, applied in one place (`check_run`), and rule 5 is a pure function of four means. Fast tests feed each of them made-up figures on both sides of every limit and pin the limits and the run settings to this design.
- `the_directory_and_the_table_agree` also fails on anything else in `rules/`: a subdirectory, a file of another kind, an extension in another case.
- The ignored tests take about 5 minutes with one worker per seed (8.5 minutes before that), not 1 to 5 minutes (section 8.2).

## 3. Decisions and rejected alternatives

- **Boxes fixed up front, against "measure first, then compare entries pairwise".** Pairwise comparison needs every file present, which parallel worktrees do not have, and it lets two designers converge on one behaviour. Boxes turn distinctness into a local check. Cost: a good rule set that misses every box is reported, not merged; the designer proposes a box and the orchestrator decides.
- **Min and max per seed, against mean and standard deviation.** "Every seed inside" is the literal meaning of stable across seeds, needs no distribution assumption, and one bad seed in eight fails it.
- **Early and late runs, against one longer run.** A single window cannot show drift. Two windows 5,000 steps apart do, and the default command stays the documented one.
- **Held-out seeds.** The designer tunes on seeds 1-8, so passing on them is partly fitting. Seeds 101-108 are an unseen check. Later milestones need the same split between fitness seeds and validation seeds.
- **Metric names (`largest_cluster_fraction`, `mean_cluster_size`): leave both.** The boxes use neither, and the recorded figures are regenerated by a test, so a rename in milestone 8 costs the same as one now. A rename today touches about 90 occurrences in 10 files (measured with grep), bumps the JSON `schema`, and would have to land before the fan-out. The catch: the index will print two columns whose names mislead in the no-cluster regime; `LIBRARY.md` repeats the two caveats from `rules/README.md`.
- **Boxes as a table in a test, against a manifest file (`rules/library.toml`) with a checking binary.** The manifest would be a second file format with its own version, error surface and hostile-input tests; milestone 4 showed what that costs. It is also the first draft of a fitness target, which belongs to milestone 9. A three-pair struct converts to data in minutes when that milestone needs it.
- **Ignored full-size test, against running it in every `cargo test`.** It costs minutes of all cores. The fast tests keep the directory, the table and the index consistent on every run; the ignored one runs when `crates/sim`, `rules/` or the table changes, and the verifier always runs it.
- **No committed JSON outputs.** They would be byte-exact evidence on this machine only, and nothing would test them.
- **Fixed slugs.** One designer, one path, no merge conflicts, no naming collisions.

## 4. Verification

- **Fast tests** pass in `cargo test`; clippy and `cargo fmt --check` are clean.
- **The ignored tests** pass on this machine. The verifier runs them independently and compares the printed rows with `rules/LIBRARY.md`.
- **The verifier should try to break it:**
  - Run each entry on a third seed set (for example 201-208) and at `--steps 20000 --burn-in 19000 --seeds 1-4`. Report any entry that leaves its box; this is information, not automatically a failure.
  - Mutate the table (swap two boxes, widen one until it overlaps another) and confirm a test fails.
  - Add a stray file to `rules/`, rename one, and empty a description: each must fail a fast test.
  - Nudge one weight of each entry by 0.05 and report which entries sit on a knife edge.
- **Cross-machine caveat.** A last-bit difference grows until the trajectories differ completely, so on another machine or build the per-seed figures change within seed spread. Entries with little margin could fail there. The held-out run is the available evidence of margin.
- **Person at the window.** The milestone needs a person to open each entry: `cargo run -p gameofme -- 1 --rules rules/<slug>.toml`. `rules/LIBRARY.md` carries the checklist, one line per entry from the last column of section 2.5. An agent cannot close this.

## 5. The brief for each rule-designer

The orchestrator sends this text, filling `<slug>`, `<sentence>`, `<box>` and `<start>` from sections 2.5 and 1.

> **Goal.** Create one rule file, `rules/<slug>.toml`, that produces this behaviour: <sentence>. It must meet the acceptance rules below. You work in your own git worktree; other designers work in parallel on other behaviours and you cannot see their files.
>
> **Scope.** Create exactly one file: `rules/<slug>.toml`. Do not create, edit or delete anything else, including `rules/README.md` and any index. Do not commit unless the orchestrator's message says to. Read `rules/README.md` (format) and `rules/sample.toml` first.
>
> **File rules.** `name = "<slug>"`. 2 to 6 colours. `r_attract <= 300`. `description`: two to four lines saying what the eye should see and the mechanism in the matrix; no metric values. Write your own rule set; do not copy presets from the reference project.
>
> **Box.** <box>, where S is `mean_speed`, C is `clustered_fraction`, N is `cluster_count`.
>
> **Starting point** (a measured scratch attempt, not a preset to keep): <start>.
>
> **Commands.** Give every command a timeout of 10 minutes. Never pass `--particles` above 1000, and never pass `--link-radius` or `--min-cluster`.
> - Search (about 0.3 s): `cargo run -q --release -p gameofme-runner -- rules/<slug>.toml --seeds 1-3 --steps 500 --burn-in 300 --particles 300 --world 876x493`. Judge S and C only; N scales with the particle count and means nothing here.
> - Standard: `cargo run -q --release -p gameofme-runner -- rules/<slug>.toml --seeds 1-8`
> - Late: the standard command plus `--steps 8000 --burn-in 7000` (up to a minute)
> - Spawn: the standard command plus `--steps 0`
> - Use seeds 1 to 8 only. Seeds from 101 up are reserved for the verifier; running them invalidates the check.
>
> **Acceptance.** All four, in both the standard and the late run unless stated:
> 1. For each bounded metric, `summary.<metric>.min` and `.max` are inside the box.
> 2. `summary.mean_speed.std <= 0.2 * summary.mean_speed.mean`, or `summary.mean_speed.max <= 3`.
> 3. `summary.mean_speed.max <= 0.9 * max_speed` of your file.
> 4. Spawn run: `summary.clustered_fraction.max <= 0.05`.
>
> Aim for the middle of the box, not its edge. Moving clusters merge over time, so a rule set that passes the standard run often fails the late one: check the late run early.
>
> **Return.** (a) The file's full text. (b) For the spawn, standard and late runs: mean, std, min and max of `mean_speed`, `clustered_fraction`, `cluster_count`, `largest_cluster_fraction`, and the exact commands. (c) Pass or fail for each acceptance rule. (d) What you tried that did not work, one line each. (e) What a person should look for in the app, and anything the eye would see that the metrics do not. (f) If you could not meet the box after about 25 candidates: your best file, how it misses, and whether a different box would describe a behaviour worth keeping.

Per-target `<start>` text comes from the first column of the section 1 table: rows 1 to 4 for `frost`, `droplets`, `continents`, `archipelago`; row 9 for `hot-gas`; row 5 for `chasers`; row 7 for `herds`; row 10 for `comets` (with the warning that it ran at 91% of `max_speed`); row 6 for `drifters`; row 8 for `crawlers` (failed late); "chain with friction 0.7 and force 200 gave S 71 to 76, C 0.25 to 0.30" for `boil`. The `pulse` brief replaces the box and acceptance with: "find a rule set whose per-run `std / mean` of speed or clustered fraction is at least 0.4 on every seed, try `--sample-every 10`, and report whether the present output can distinguish it from noise".

**Who writes the index:** the implementer, in task 3, from the test's printed rows and the designers' reports. No designer touches it.

## 6. Open decisions for the user

| # | Question | Default if unanswered |
|---|---|---|
| 1 | **Permission.** `cargo run` is not in `.claude/settings.json`, so twelve parallel designers will each prompt on every runner call. Add `Bash(cargo run -q --release -p gameofme-runner -- *)`? Only you change that list. | Add it before the fan-out. |
| 2 | **Commit first.** `BACKLOG.md` and `CLAUDE.md` are modified and uncommitted; worktrees are cut from the last commit, so designers would read the old `CLAUDE.md`. | Commit them, with this design, before the worktrees are made. |
| 3 | **Concurrency.** Each runner call uses up to 8 cores. Twelve at once is correct but slow. | Waves of four designers. |
| 4 | **Metric names.** Leave `largest_cluster_fraction` and `mean_cluster_size`, or rename now? | Leave; revisit in milestone 8. |
| 5 | **Segregation metric now?** It would let a "territories" entry into the library, at the cost of a core change and a schema bump before the fan-out. | No; record the gap. |
| 6 | **`pulse`.** Merge a candidate that no test can certify, marked as unverified? | No; keep its report and file text in the design's results section. |
| 7 | **`frost` as an entry.** It is a control, not a spectacle. | Keep it; it counts toward the eight. |
| 8 | **Cross-machine reproducibility** (open since milestone 4). This design does not need it: boxes tolerate last-bit differences in principle. | Leave as is. |

## 7. Implementation tasks, in order

Before these: the orchestrator merges each passing designer branch (one new file each, so no conflicts) and decides on any proposed new box.

1. **Fast library tests.** File: `crates/runner/tests/rule_library.rs` (new). Write `Target`, `TARGETS` for the merged entries, and the five fast tests of section 2.7; the index test may be marked ignored until task 3. Done means: `cargo test -p gameofme-runner --test rule_library` passes; removing a file, renaming one, or overlapping two boxes makes a named test fail (show each once, then revert); clippy clean.
2. **Full-size box tests.** Same file. The two ignored tests of section 2.7, with the Markdown row output. Done means: the ignored command in section 2.7 passes, prints one row per entry and run, and reports all failing entries in one panic message when a box is deliberately tightened.
3. **The index.** Files: `rules/LIBRARY.md` (new), `rules/README.md` (one paragraph pointing to it and stating the naming rule). Content as in section 2.6, figures pasted from task 2's output, the person checklist, and the three metric gaps. Enable the index test. Done means: all fast tests pass; every figure in the index appears in the test's output from the same commit.
4. **Project documents.** Files: `CLAUDE.md` (current state, the new test command, `rules/` description), `BACKLOG.md` (milestone 5 status, leftovers: the three missing metrics, the two metric names, any failed targets), `.claude/agents/rule-designer.md` (the three named runs, the held-out rule, the late-run warning), and section 8 "Results" appended to this design. Done means: each file matches what was built; no number is stated without its command.

Then the verifier (section 4), then the reviewer on the whole diff, then the person at the window.

## 8. Results (2026-12-15)

Figures in this section come from the harness log of task `rule-library`; the entry is given in brackets. The per-entry figure tables are in `rules/LIBRARY.md` and are not repeated here.

### 8.1 Built

- **Nine entries:** `frost`, `droplets`, `continents`, `archipelago`, `hot-gas`, `chasers`, `herds`, `drifters`, `boil`. Each has the box of section 2.5, unchanged, as a row of `TARGETS`.
- **Three targets rejected.** Their files and the designers' notes are in `docs/design/05-rejected/`.
  - `crawlers`: met its box at steps 2,000 and 8,000 and kept coarsening: mean speed 6.72, then 11.08, then 13.95 to 17.39 at 20,000 steps on seeds 1-4, against a ceiling of 16 [#1337]. Rule 5 was added because of it.
  - `comets`: passed the standard run (speed 127.4 to 143.8) and failed the late run (94.1 to 226.0, a spread across seeds of 35.4% of the mean) [#1337].
  - `pulse`: 29 candidates, none met the bar of a per-run speed `std / mean` of at least 0.4 on every seed. The best reached it on 4 of 8 seeds and its mean speed was still rising between windows, by up to 2.3 times [#1232]. A run that is dying keeps a high ratio because its mean shrinks with its spread [#1200], so the ratio in one window certifies nothing. Oscillation needs a metric computed from the time series.
- **Open decisions of section 6:** the defaults were taken for 3 to 8 [#918]. The runner entry of decision 1 is in `.claude/settings.json` as `Bash(cargo run -q --release -p gameofme-runner *)`, without the `-- ` this design proposed, so cargo flags are admitted as well [#1478].

### 8.2 Verification

Two verifier passes and one review. The only entry that failed was `herds`, which was retuned and then held.

- **First pass, at `8fe9084`** [#1337]. All 45 figures printed by the full-size tests equalled `rules/LIBRARY.md`. All nine entries stayed in their boxes on a third seed set (201-208, standard and late) and at 20,000 steps on seeds 1-4, with drift inside the limits. `boil`: 0 of 256 seeds under its clustered floor. `herds` failed: no permanent runaway in 200,000 steps, but short-lived fast trains took 5 of 128 unseen seeds (301-428) over the speed ceiling of 65 in the late run, and 4 of the 16 blocks of eight seeds failed rules 1 and 2. On seeds 401-408 the late run gave a mean speed of 40.8 to 85.8.
- **Knife edges under a 0.05 nudge** [#1337]: `continents` breaks on any change that makes its matrix asymmetric, even in one cell; `boil` breaks on a class-wide change of its previous-colour weight either way.
- **`herds` retuned** on 2026-12-13 [#1397]: next 0.6 to 0.9, `r_peak` 50 to 30, `force_strength` 100 to 66, friction 2.0 to 1.6. On the way, one candidate passed the previous-colour +0.05 nudge on 32 seeds and failed it on 7 of 128: 16 to 32 seeds under-detect a late event that happens on about 5% of seeds.
- **Test gaps closed** after the first pass [#1352]: mutations of the rule 1 to 4 checks and stray files in `rules/` had survived the fast tests; they now fail one.
- **Second pass, at `f528929`.**
  - The full-size tests pass, and the rows of the eight entries that were not changed are character for character those of `rules/LIBRARY.md` [#1417]. Mutated copies of the test showed each of rules 1 to 5 failing at full size, and that the speed cap is read from the file [#1428].
  - `herds` on unused seeds 501-628: 0 of 128 outside the box on the standard run and on the late run; 32 of 32 blocks of eight pass the box and rule 2 [#1449].
  - `herds` for 200,000 steps on four seeds: no train. Highest sample speed 66.6, largest sample cluster 0.303, no stretch above 0.20 longer than 140 steps; 0 of 39,604 sliding 1,000-step windows outside the box [#1464].
  - `herds` under class-wide nudges of its previous-colour weight, late run [#1462]: at +0.05 and at -0.05, 0 of 64 seeds outside, with margins of 3.9 on the speed floor and 0.011 on the clustered floor; at -0.10, 31 of 32 under the clustered floor; at +0.10 a full train on 1 of 32 (mean speed 128.9).
  - `herds` against `boil` on the same 128 seeds [#1470]: only `clustered_fraction` separates them (0.684 to 0.768 against 0.375 to 0.476); speed and cluster count overlap completely.
- **Review** of `0258800..f528929` [#1478]: nothing blocking in the test code or the nine files. Its findings were text that no longer matched the files, fixed in the closing documents pass, and the points of section 8.4.
- **Cost.** The full-size command took 570.9 s when first run [#1216], 497.6 s in the first pass [#1337] and 504.7 s in the second [#1417], each time with 5 workers for 8 seeds because the test inherited `jobs` from the default of five seeds. With one worker per seed, and with the `herds` regression run added, it took 304.0 s on 2026-12-15 (load average 15 from outside the session when it started), and printed all 36 rows and 9 drift lines of `rules/LIBRARY.md` character for character.
- **Not verified by anyone:** the window. No claim about colour, direction of motion or the lifetime of a group is measured. Another machine or build has not been tried.

Process notes: the machine suspends background jobs between an agent's tool calls, so long runs need `caffeinate -i` and a timeout [#1428]; and stability claims need 64 or more unseen seeds, for the reason given under the retune above [#1397].

### 8.3 Amendments made while building

- **Rule 5 (drift)** and **rule 3 on the held-out run**: see the amendment in section 2.2.
- **The test file** grew beyond section 2.7: see the amendment there.
- **Descriptions carry some proportions in words** ("over a quarter of the particles loose"), where section 2.6 says no metric values. `herds` needed it: its old text called 28% of the particles "a thin scatter of strays".
- **The index** marks every description claim that no metric covers as unverified, and has a section on what the metrics cannot see. Section 2.6 asked only for "what to look for".
- **`rules/README.md`** gained one paragraph pointing to the index.

### 8.4 Left open

Listed with their detail in `BACKLOG.md`, section 5:

- No fast test steps a library entry, so only the ignored full-size command sees a change in `crates/sim` move entries out of their boxes.
- Rule 3 can be met by raising `max_speed`; nothing bounds it. All nine entries use 200.
- `frost`'s box accepts any rule set that comes to rest with nothing clustered, and the metrics cannot tell it from the spawn.
- Rule 5 does not cover `clustered_fraction`, and takes no count ratio below 5 clusters.
- The "Box" lines of the index are copied by hand from `TARGETS`; they agree today, 9 of 9, and nothing tests it.
- The boxes live in test code and have to become data before milestone 9 can score against them.
- `archipelago`'s fastest held-out seed has a mean speed of 1.781 against the at-rest limit of 3, the highest in the tables of the four entries at rest.
- Metric gaps: colour segregation, direction of motion, cluster lifetime, cluster extent, the share of particles at the speed cap, and anything computed from the time series.

