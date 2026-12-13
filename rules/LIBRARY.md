# The rule library

The library is the set of rule files in this directory that each produce one named behaviour
and are tested to keep producing it. `sample.toml` is the format sample and is not an entry.
The file format is described in [`README.md`](README.md).

Each entry owns a **box**: a range on each of three metrics from the headless runner
(`mean_speed`, `clustered_fraction`, `cluster_count`). The boxes are pairwise separated, so
an entry that stays in its box is distinct from every other entry. The box is the tested
claim. The tables of figures below are a dated snapshot of one run of the tests.

The boxes, the stability rules and the tests are in `crates/runner/tests/rule_library.rs`;
the design is `docs/design/05-rule-library.md`.

## How the figures were measured

Every figure in the per-entry tables was printed by this command, and pasted from its output:

```text
cargo test --release -p gameofme-runner --test rule_library -- --ignored --nocapture
```

It steps every entry at the runner's defaults (1,000 particles, a 1600x900 world, 2,000 steps
with a burn-in of 1,000, the default cluster definition) in three named runs, plus the spawn:

| Run | Runner flags | Purpose |
|---|---|---|
| spawn | `--seeds 1-8 --steps 0` | The starting state alone: the no-structure baseline. |
| standard | `--seeds 1-8` | The seeds the entry was tuned on. |
| late | `--seeds 1-8 --steps 8000 --burn-in 7000` | The same seeds 6,000 steps later, to show drift. |
| held-out | `--seeds 101-108` | Seeds no designer ran. |

- **Commit:** `0258800`, with uncommitted changes in the working tree: the nine entry files,
  the test file and this index were not yet committed when the figures were taken.
- **Date:** 2026-12-12.
- **Machine:** Apple M1 Pro (10 cores, arm64), macOS 14.2.1, rustc 1.100.0, release build.
- **The figures reproduce only for the same build on the same machine.** On another machine
  or build a last-bit difference grows until the trajectories differ, and the per-seed figures
  move within the spread between seeds. The boxes are meant to hold anyway; the figures are not.

How to read a table:

- `mean_speed`, `clustered_fraction` and `cluster_count` are given as the lowest to the
  highest per-seed run mean (`summary.<metric>.min` to `.max`). These are the values the box
  is checked against.
- `largest_cluster_fraction` and `mean_cluster_size` are the mean across seeds. They are
  recorded and not part of any box. Two caveats, repeated from `README.md`:
  - `largest_cluster_fraction` is the largest connected group as a fraction of all particles,
    **even when that group is smaller than the minimum cluster size**. It can be above 0 while
    `cluster_count` is 0.
  - `mean_cluster_size` is 0 when there are no clusters. It is not "undefined" or missing.
- **Drift** is the late run's mean divided by the standard run's mean, for speed and for
  cluster count. The test requires each ratio to be within 0.8 to 1.25. The speed ratio is
  taken only when either mean speed is above 3, and the count ratio only when either mean
  count is at least 5; otherwise the test prints a dash and the ratio is "not taken".

An entry is stable when, in the test: every seed is inside the box in the standard, late and
held-out runs; the spread of speed across seeds is at most 20% of its mean, unless the entry
is at rest; no seed's mean speed is above 90% of the file's `max_speed`; the spawn alone has
a clustered fraction of at most 0.05; and the drift ratios are within their limits.

**Nobody has looked at any entry in the app yet.** Agents cannot see the window. Every "what
a person should look for" list below is a designer's expectation from the rule file and the
metrics, not an observation. A claim marked **unverified** is one the file's description
makes that no metric can check.

## frost

Everything repels: particles spread out evenly and come to rest.

- **File:** [`frost.toml`](frost.toml)
- **Box:** `mean_speed` at most 3, `clustered_fraction` at most 0.02, `cluster_count` unbounded.
- **Mechanism:** Every weight is -1, so no pair attracts at any distance and colour makes no difference to the motion. The particles push each other apart until the spacing is even, and friction removes what motion is left.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 0.289 to 0.754 | 0.000 to 0.000 | 0.0 to 0.0 | 0.005 | 0.0 |
| late | 0.003 to 0.176 | 0.000 to 0.000 | 0.0 to 0.0 | 0.005 | 0.0 |
| held-out | 0.373 to 0.611 | 0.000 to 0.000 | 0.0 to 0.0 | 0.006 | 0.0 |

- **Drift, late / standard:** mean speed not taken; cluster count not taken.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - An evenly spaced, roughly hexagonal lattice of mixed colours within seconds, then stillness.
  - A few slow rearrangements where the lattice has defects are expected.
  - This is the control entry. The metrics cannot tell it from an unstepped spawn: both read zero clusters (compare the spawn row with the late row above). Only the regular spacing does, and only a person can see that.

## droplets

Many small mixed-colour clumps that form and then freeze in place.

- **File:** [`droplets.toml`](droplets.toml)
- **Box:** `mean_speed` at most 3, `clustered_fraction` at least 0.85, `cluster_count` at least 25.
- **Mechanism:** Every colour attracts every other and the matrix is symmetric, so nothing chases anything and motion only runs down. Unlike colours pull harder (1.0) than like ones (0.6); the short default reach (`r_attract` 75) sets how many clumps there are.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 0.163 to 0.524 | 0.954 to 0.987 | 38.0 to 46.0 | 0.048 | 23.4 |
| late | 0.004 to 0.016 | 0.954 to 0.987 | 38.0 to 46.0 | 0.048 | 23.5 |
| held-out | 0.206 to 0.394 | 0.929 to 0.980 | 36.0 to 43.0 | 0.051 | 24.3 |

- **Drift, late / standard:** mean speed not taken; cluster count 0.996.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - Dozens of small round clumps (the count and size are the `cluster_count` and `mean_cluster_size` columns above), formed in the first seconds. Press `R` to watch the formation again.
  - Check that the motion left over is rearrangement inside clumps, not clumps creeping.
  - **Unverified:** That each clump holds all six colours interleaved. The file's description says unlike colours pull harder "which keeps each clump mixed"; no metric sees colour.

## continents

A few large bodies that between them hold nearly every particle, at rest.

- **File:** [`continents.toml`](continents.toml)
- **Box:** `mean_speed` at most 3, `clustered_fraction` at least 0.90, `cluster_count` at most 10.
- **Mechanism:** A symmetric, all-positive matrix: a colour is drawn most to itself (1.0) and less to colours farther round the ring of six (0.6, 0.3, 0.1). The long reach (`r_peak` 100, `r_attract` 300) lets each body sweep up everything in a wide circle.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 0.013 to 0.036 | 0.999 to 1.000 | 3.0 to 5.0 | 0.372 | 254.0 |
| late | 0.001 to 0.004 | 0.999 to 1.000 | 3.0 to 5.0 | 0.372 | 254.0 |
| held-out | 0.023 to 0.038 | 0.995 to 1.000 | 4.0 to 6.0 | 0.338 | 214.3 |

- **Drift, late / standard:** mean speed not taken; cluster count not taken.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - A handful of bodies (the `cluster_count` column above).
  - The main doubt: each body may be a tight dot and not a broad landmass. Nothing measures a cluster's physical extent.
  - The long reach may drop the app below 60 steps a second while the bodies form; the window title shows the rate.
  - A body that lies across the world edge shows as two halves on opposite sides.
  - **Unverified:** That neighbouring colours sit side by side in sectors or bands inside a body.

## archipelago

Part of the particles condense into small groups while the rest stay scattered, and everything comes to rest.

- **File:** [`archipelago.toml`](archipelago.toml)
- **Box:** `mean_speed` at most 3, `clustered_fraction` 0.30 to 0.65, `cluster_count` unbounded.
- **Mechanism:** Colours 0 to 2 (land) attract themselves and each other (0.8) and are pushed off by colours 3 to 5 (-0.5). Colours 3 to 5 (sea) are repelled by every colour (-0.8) and never gather, so the clustered fraction cannot rise far above the land's share of the particles.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 0.391 to 1.011 | 0.436 to 0.485 | 21.0 to 26.0 | 0.040 | 19.8 |
| late | 0.034 to 0.318 | 0.436 to 0.490 | 21.0 to 25.0 | 0.040 | 20.4 |
| held-out | 0.440 to 1.781 | 0.383 to 0.512 | 20.7 to 27.0 | 0.037 | 19.7 |

- **Drift, late / standard:** mean speed not taken; cluster count 0.977.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - Compact islands of colours 0 to 2 (their number is the `cluster_count` column above) in an even sea of colours 3 to 5, with an empty shore ring round each island.
  - Some land sits in groups below the minimum cluster size of 10 and should appear as tiny islets. The designer put this at about 5% of the particles; that figure is the designer's and is not in the tables above.
  - **Unverified:** That islands are made of land colours only and the sea stays out of them.

## hot-gas

Fast disordered motion with no lasting structure.

- **File:** [`hot-gas.toml`](hot-gas.toml)
- **Box:** `mean_speed` at least 100, `clustered_fraction` at most 0.10, `cluster_count` unbounded.
- **Mechanism:** Each colour is drawn to the next three colours round the ring (+1) and flees the previous two (-1), so every pair is a pursuit that never closes; the diagonal of -0.5 stops same-colour knots. Friction is 0.15, far below the default 2.0, so the pursuit forces keep adding speed.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 138.061 to 140.961 | 0.002 to 0.004 | 0.2 to 0.4 | 0.009 | 2.3 |
| late | 138.391 to 142.190 | 0.001 to 0.005 | 0.1 to 0.5 | 0.009 | 3.2 |
| held-out | 138.824 to 141.581 | 0.001 to 0.007 | 0.1 to 0.5 | 0.009 | 3.3 |

- **Drift, late / standard:** mean speed 1.001; cluster count not taken.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - A uniform, fast, colour-mixed field in which no blob survives more than a moment.
  - The mean speed (above) is high against the file's `max_speed` of 200, so some particles sit on the cap. It may read as flicker.
  - **Unverified:** That the colours stay mixed.
  - **Unverified:** That there is no net flow and there are no lanes. The ring matrix has a handedness, and no metric measures direction.

## chasers

Colours pursue each other in loose, short-lived groups.

- **File:** [`chasers.toml`](chasers.toml)
- **Box:** `mean_speed` 25 to 65, `clustered_fraction` at most 0.25, `cluster_count` unbounded.
- **Mechanism:** Six colours in a ring of pursuit: each is strongly drawn to the next colour (0.9), pushed away by the previous one (-0.5), weakly drawn to its own kind (0.25) and indifferent to the other three. Friction is 1.7, a little below the default.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 45.092 to 47.666 | 0.082 to 0.107 | 5.9 to 7.9 | 0.021 | 13.7 |
| late | 43.998 to 47.041 | 0.091 to 0.108 | 7.1 to 7.9 | 0.020 | 13.4 |
| held-out | 43.846 to 47.703 | 0.073 to 0.116 | 5.3 to 8.9 | 0.020 | 13.7 |

- **Drift, late / standard:** mean speed 0.986; cluster count 1.019.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - The whole field in motion: small bands of one colour trailing the next colour in the ring and breaking up within seconds.
  - **Unverified:** That the motion is directed pursuit and not fast noise.
  - **Unverified:** That the groups are short-lived. No metric measures how long a cluster lasts.

## herds

Cohesive groups that travel together.

- **File:** [`herds.toml`](herds.toml)
- **Box:** `mean_speed` 25 to 65, `clustered_fraction` at least 0.60, `cluster_count` unbounded.
- **Mechanism:** Six colours in a one-way chain: each is drawn to the next colour (0.6) and weakly to its own kind (0.15), and ignores the rest. The followed colour does not respond, so every group is pulled forward. `r_attract` is 85.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 37.418 to 47.018 | 0.780 to 0.833 | 19.0 to 24.3 | 0.108 | 39.8 |
| late | 34.911 to 49.499 | 0.763 to 0.828 | 18.4 to 23.3 | 0.127 | 38.9 |
| held-out | 39.756 to 47.853 | 0.767 to 0.823 | 18.8 to 22.1 | 0.116 | 39.2 |

- **Drift, late / standard:** mean speed 0.998; cluster count 1.003.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - Mixed-colour groups moving steadily in different directions, with strays between them (the group count and size are the `cluster_count` and `mean_cluster_size` columns above; the strays are one minus `clustered_fraction`).
  - This entry needs a long watch. The designer found that neighbouring settings (slightly more self weight or reach) merge into one fast train after thousands of steps: the entry is one step in self weight or reach from a late-run runaway. Let one seed run for several minutes and check that no train swallows the rest.
  - **Unverified:** That the groups are trains in chain order.
  - **Unverified:** That a group keeps its heading.

## drifters

Slow, loose pursuit: colours trail each other in unhurried, short-lived groups.

- **File:** [`drifters.toml`](drifters.toml)
- **Box:** `mean_speed` 5 to 16, `clustered_fraction` at most 0.25, `cluster_count` unbounded.
- **Mechanism:** The same ring of pursuit as `chasers` (self 0.35, next 0.8, previous -0.6) with a faint push from the other three colours (-0.1), which keeps groups from growing, and friction 9, which keeps the chase at a walk.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 9.402 to 10.835 | 0.070 to 0.125 | 5.9 to 9.3 | 0.018 | 12.9 |
| late | 9.561 to 10.936 | 0.088 to 0.123 | 6.5 to 9.2 | 0.019 | 13.5 |
| held-out | 9.466 to 11.026 | 0.070 to 0.107 | 5.8 to 8.5 | 0.018 | 12.8 |

- **Drift, late / standard:** mean speed 1.007; cluster count 1.072.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - A mostly scattered field at a walk, with a few small groups forming and dissolving (their number and size are the `cluster_count` and `mean_cluster_size` columns above).
  - The background repulsion may make the scattered particles look like a static lattice.
  - **Unverified:** That colours trail each other.
  - **Unverified:** That the groups dissolve and are not a fixed, permanent set.

## boil

About half the particles are in groups that keep forming and breaking up, in lively motion.

- **File:** [`boil.toml`](boil.toml)
- **Box:** `mean_speed` at least 25, `clustered_fraction` 0.35 to 0.50, `cluster_count` unbounded.
- **Mechanism:** The `herds` chain (self 0.15, next 0.6, `r_attract` 85) plus one more weight: each colour backs away a little (-0.18) from the colour that follows it. The chain builds trains and the flee weight keeps pulling them apart.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 38.299 to 42.888 | 0.378 to 0.467 | 18.7 to 23.1 | 0.050 | 20.4 |
| late | 38.335 to 43.368 | 0.399 to 0.472 | 18.6 to 22.3 | 0.054 | 21.4 |
| held-out | 38.007 to 41.252 | 0.367 to 0.450 | 19.1 to 23.2 | 0.050 | 20.4 |

- **Drift, late / standard:** mean speed 0.998; cluster count 0.969.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - Short mixed-colour trains that gather, run and shed members, with about as many loose particles streaming between them.
  - It is the `herds` matrix plus one flee weight of -0.18, so judge whether it looks like a different behaviour from `herds` or just like smaller herds.
  - Margin: the clustered box is 0.15 wide, and the designer reported the tuning seeds about 0.03 from each edge. Compare the `clustered_fraction` column above with the box.
  - **Unverified:** Turnover. The same set of trains with fraying edges would give the same figures; no metric measures cluster lifetime or membership.

## Window checklist

For a person. Run each command, watch for a minute or more, and record the date and what was
seen in the entry's "Seen at the window" line. In the app, `R` restarts with the next seed,
left-drag pans, scroll zooms and `F` resets the view.

The app's default setup (1,000 particles, a 1600x900 world) is the same as the runner's, so
the window shows the state the figures describe.

- [ ] `cargo run -p gameofme -- 1 --rules rules/frost.toml`: an even lattice that stops; it must look different from the first frame, which the metrics cannot tell it from.
- [ ] `cargo run -p gameofme -- 1 --rules rules/droplets.toml`: many small clumps that form and freeze; are the clumps colour-mixed?
- [ ] `cargo run -p gameofme -- 1 --rules rules/continents.toml`: a few bodies holding nearly everything; are they landmasses or tight dots, and how do colours arrange inside?
- [ ] `cargo run -p gameofme -- 1 --rules rules/archipelago.toml`: islands of colours 0 to 2 in a sea of colours 3 to 5; does the sea stay out of the islands?
- [ ] `cargo run -p gameofme -- 1 --rules rules/hot-gas.toml`: fast, mixed, structureless; any net flow, lanes or flicker?
- [ ] `cargo run -p gameofme -- 1 --rules rules/chasers.toml`: bands trailing the next colour; is it pursuit or jitter, and do groups break up?
- [ ] `cargo run -p gameofme -- 1 --rules rules/herds.toml`: groups travelling together; chain or blob shapes, and after several minutes has one train swallowed the rest?
- [ ] `cargo run -p gameofme -- 1 --rules rules/drifters.toml`: `chasers` in slow motion; do groups dissolve, or does it look like a static lattice?
- [ ] `cargo run -p gameofme -- 1 --rules rules/boil.toml`: trains forming and breaking; is there turnover, and is it a different behaviour from `herds`?

## Targets not in the library

The design named twelve targets. Nine became entries. The figures in this section come from
the designers' and the orchestrator's reports; they were not measured again for this index
and are not in the test's output.

- **crawlers** (nearly everything in clumps that creep; `mean_speed` 5 to 16,
  `clustered_fraction` at least 0.85). Rejected as not stable. It met its box at steps 2,000
  and 8,000 but kept coarsening: mean speed 6.7, then 11.1, and 14.0 to 17.4 at 20,000 steps
  (seeds 1-4), which is outside the box. Its box was wide enough to hide the drift at the two
  checkpoints. This is the case the drift rule was added for.
- **comets** (compact bodies moving fast; `mean_speed` at least 100, `clustered_fraction` at
  least 0.80). Passed the standard run (speed 127 to 144, clustered 0.88 to 0.91) and failed
  the late run (speed 94 to 226, a spread across seeds of 35% of the mean). The bodies the
  cluster metric counts are collapsed blobs whose drive grows with their size, so as bodies
  merge the speed comes to depend on body size.
- **pulse** (a rule set whose speed or clustering swings in time). A probe with no box; the
  present output cannot certify oscillation. Result pending.

## What the metrics cannot see

The boxes use three numbers. These are the things the designers needed and could not measure,
and they are why every entry still needs a person at the window:

- **Colour.** The colour composition of a cluster, or how segregated the colours are. "Mixed",
  "land only" and "side by side in bands" are all unverified for this reason.
- **Direction of motion.** Whether neighbours move the same way (velocity alignment), the
  velocity of a cluster's centre of mass, and whether a heading persists. Pursuit against
  jitter, and travelling against vibrating in place, cannot be told apart.
- **Lifetime.** How long a cluster lasts and how fast its membership turns over. "Short-lived"
  and "keep forming and breaking up" are unverified for this reason.
- **Extent.** The physical size of a cluster: a tight dot and a broad body of the same
  membership read the same.
- **The distribution of speed.** A percentile of particle speed, or the fraction of particles
  at `max_speed`. The mean alone cannot tell a few moving particles from everything creeping,
  or show how much of a fast entry sits on the cap.
- **Anything computed from the time series.** A period, an autocorrelation, a trend. The
  late / standard ratio is the only such figure the test has.
- **The difference between `frost` and the spawn.** Both read zero clusters; a measure of how
  regular the spacing is would separate them.
