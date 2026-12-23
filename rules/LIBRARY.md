# The rule library

The library is the set of rule files in this directory that each produce one named behaviour
and are tested to keep producing it. `sample.toml` is the format sample and is not an entry.
The file format is described in [`README.md`](README.md).

There are eleven entries of two kinds:

- **Nine static entries**, whose particles keep their colour: `frost`, `droplets`,
  `continents`, `archipelago`, `hot-gas`, `chasers`, `herds`, `drifters` and `boil`.
- **Two dynamic entries**, whose particles change colour as they run: [`cycle`](#cycle),
  whose rule file has a `[conversion]` table, and [`chain`](#chain), whose rule file has a
  `[conversion]` and an `[energy]` table.

Each static entry owns a **box**: a range on each of three metrics from the headless runner
(`mean_speed`, `clustered_fraction`, `cluster_count`). The boxes are pairwise separated, so
a static entry that stays in its box is distinct from every other static entry. The box is
the tested claim. The tables of figures below are dated snapshots of runs of the tests.

The static boxes, the stability rules and the tests are in
`crates/runner/tests/rule_library.rs`; the design is `docs/design/05-rule-library.md`.

A dynamic entry is judged on how the populations of its colours move, so its box is a set of
lower limits on three population figures (`survival_fraction`, `min_amplitude`,
`min_cycles`); an entry with an `[energy]` table also has a range on `starved`, the number of
starvations after the burn-in. The dynamic boxes and their tests are in
`crates/runner/tests/dynamic_library.rs`; the design is `docs/design/07-dynamic-rules.md`.
A dynamic box is not compared with the static boxes or with another dynamic box.

## How the figures were measured

This section is about the nine static entries. The figures of the dynamic entries come
from other commands, which their own sections ([`cycle`](#cycle) and [`chain`](#chain)) name.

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

The same command also runs `herds` alone on seeds 401-408 with the late settings, a regression
test for a fault those seeds once showed (see [`herds`](#herds)). Its row is not in any table
here.

- **Commit and date, every entry but `herds`:** `0258800` on 2026-12-12, with uncommitted
  changes in the working tree: the nine entry files, the test file and this index were not
  yet committed when the figures were taken.
- **Commit and date, `herds`:** the file was retuned on 2026-12-13, so its table and drift
  line come from a later run of the same command: 2026-12-13, on the working tree that was
  then committed as `f528929`. In that run the rows and drift ratios of the other eight
  entries came out character for character as they are printed here. A run on 2026-12-15,
  after the test was changed to use one worker per seed, printed all 36 rows and 9 drift
  lines of this index character for character.
- **Figures that are not from that command** are marked where they appear, with their seeds
  and date. They are in the `herds` and `boil` sections and under "Targets not in the
  library", and come from the verifier's and the designers' own runner calls.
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

A static entry is stable when, in the test: every seed is inside the box in the standard, late and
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
- **Mechanism:** Each colour is drawn to the next three colours round the ring (+1) and flees the previous two (-1). Twelve of the fifteen colour pairs are therefore pursuits (one colour drawn, the other fleeing); the three opposite pairs, (0,3), (1,4) and (2,5), attract each other (+1 both ways). The diagonal of -0.5 stops same-colour knots. Friction is 0.15, far below the default 2.0, so the pursuit forces keep adding speed.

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
- **Mechanism:** Six colours in a one-way chain: each is drawn to the next colour (0.9) and weakly to its own kind (0.15), and ignores the rest. The followed colour does not respond, so every group is pulled forward. The pull peaks just outside the repulsion radius (`r_repel` 25, `r_peak` 30) and reaches to `r_attract` 85; `force_strength` is 66 and friction 1.6, both below the defaults of 100 and 2.0.

| Run | mean_speed | clustered_fraction | cluster_count | largest_cluster_fraction (mean) | mean_cluster_size (mean) |
|---|---|---|---|---|---|
| spawn | 0.000 to 0.000 | 0.000 to 0.000 | 0.0 to 0.0 | 0.007 | 0.0 |
| standard | 38.898 to 43.266 | 0.686 to 0.735 | 22.3 to 27.5 | 0.086 | 29.6 |
| late | 37.636 to 43.154 | 0.709 to 0.740 | 22.5 to 26.2 | 0.088 | 30.1 |
| held-out | 38.433 to 43.219 | 0.700 to 0.736 | 23.2 to 26.8 | 0.086 | 29.1 |

- **Drift, late / standard:** mean speed 0.995; cluster count 0.998.
- **Why these parameters.** The first version of this file (next 0.6, `r_peak` 50, `force_strength` 100, friction 2.0) passed the standard, late and held-out runs. On unseen seeds, late in the run, its groups sometimes merged into one fast train: 5 of 128 seeds (301-428) had a mean speed above the ceiling of 65. The file was retuned on 2026-12-13. What the designer's runs support, and no more:
  - A pull that peaks close to the repulsion radius, with a weaker force scale, suppressed the merging into trains at a given level of clustering.
  - Higher friction made trains worse, not better.
  - The previous-colour weight (0 in this file) is the dial the outcome is most sensitive to. Raising the matrix weights against `force_strength` shrinks the effect of a nudge of a given size.
  - These are findings from runs. Nobody has explained the mechanism, and nothing shows that these parameters rule a train out.
- **Measured on unseen seeds** (the verifier's runner calls on 2026-12-15, runner defaults; not printed by the test command):
  - Seeds 501-628, standard and late runs: 0 of 128 seeds outside the box in either run. Over both runs `mean_speed` was 34.04 to 48.24, `clustered_fraction` 0.684 to 0.768 and `cluster_count` 20.3 to 29.3.
  - What the state is made of, same seeds: about 24 groups with a mean size of about 30. About 28% of the particles are outside the groups: 15% alone, the rest in groups of 2 to 9, below the minimum cluster size.
  - 200,000 steps on four seeds (581, 568, 501, 502), sampled every 20 steps: no train. After step 1,000 the highest single-sample speed was 66.6 and the largest single-sample cluster 0.303 of the particles. Partial merges happen and break up: the longest stretch with a largest cluster above 0.20 was 140 steps. (The first version reached 81 to 108 and 0.37 to 0.55.)
- **How close to the edge** (the verifier's runs on 2026-12-15, late settings, seeds from 501; the previous-colour weight changed for all six colours at once):
  - +0.10: a train comes back on 1 of 32 seeds (seed 513: mean speed 128.9, mean largest cluster 0.60).
  - -0.10: 31 of 32 seeds fall under the clustered floor; `clustered_fraction` is 0.52 to 0.60 across the 32.
  - +0.05 and -0.05: inside the box on 64 of 64 seeds each way. The margins are thin: 0.011 on the clustered floor at -0.05 (lowest seed 0.611 against 0.60) and 3.9 on the speed floor at +0.05 (lowest seed 28.90 against 25).
  - So the file held against a nudge of 0.05 in this weight on 64 seeds and did not hold against 0.10, on either side.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - Groups in motion with many loose particles between them (the group count and size are the `cluster_count` and `mean_cluster_size` columns above; the loose particles are one minus `clustered_fraction`, more than a quarter). The first version had larger, tighter groups; whether these still read as herds is a judgement for the eye.
  - A long watch. Let one seed run for several minutes and check that no train swallows the rest. A place to look: `cargo run -p gameofme -- 581 --rules rules/herds.toml`. In the runner, between steps 6,600 and 7,200 of that seed (110 to 120 s at 60 steps a second), the largest group grows to about 300 particles (0.303) and the mean speed touches 66; by step 7,400 the largest group is back to about 100. In the window that group should form and break up within seconds. If it stays and grows, that is the train.
  - **Unverified:** That the groups are mixed-colour.
  - **Unverified:** That the groups are trains in chain order.
  - **Unverified:** That a group travels and keeps its heading. The mean speed says particles move, not that groups do.
  - **Unverified:** That groups shed and pick up members when they meet, or how long a group lasts.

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
- **Mechanism:** A one-way chain: each colour is drawn to the next (0.6) and weakly to its own kind (0.15), and backs away a little (-0.18) from the colour that follows it; `r_attract` is 85. The chain builds trains and the flee weight keeps pulling them apart. It has the chain shape, self weight and `r_attract` of `herds`, and the two files differ in five values: next 0.6 here against 0.9 there, previous -0.18 against 0, `r_peak` 50 against 30, `force_strength` 100 against 66, friction 2.0 against 1.6.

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
  - Judge whether it looks like a different behaviour from `herds` or just like smaller, looser herds. Only one metric tells them apart. On seeds 501-628, standard and late runs (the verifier's runner calls on 2026-12-15; not printed by the test command), `clustered_fraction` was 0.375 to 0.476 for `boil` and 0.684 to 0.768 for `herds`, with no seed of either outside its box. Speed and cluster count overlap completely: 36.7 to 43.7 and 16.5 to 23.1 for `boil`, 34.0 to 48.2 and 20.3 to 29.3 for `herds`.
  - Margin: the clustered box is 0.15 wide, and the designer reported the tuning seeds about 0.03 from each edge. Compare the `clustered_fraction` column above with the box. On the 128 seeds above the nearest seed was 0.025 from the floor and 0.024 from the ceiling.
  - **Unverified:** Turnover. The same set of trains with fraying edges would give the same figures; no metric measures cluster lifetime or membership.

## cycle

A dynamic entry. Three colours convert each other in a ring and their populations rise and fall in turn. No colour was lost within 20,000 steps on the seeds tried; in a much longer run a colour can be lost, and the field is then one colour for good (see "Slow extinction" below).

- **File:** [`cycle.toml`](cycle.toml)
- **Kind:** dynamic. The file is format 2 and has a `[conversion]` table.
- **Box:** `survival_fraction` at least 0.9; on every surviving seed, `min_amplitude` at least 0.25 and `min_cycles` at least 15. The run is 1,000 particles in a 1600x900 world for 6,000 steps, with the figures taken from step 1,000 on over a record every 10 steps. The box is the `cycle` row of `DYNAMIC` in `crates/runner/tests/dynamic_library.rs`.
- **Mechanism:**
  - Conversion: colour 0 turns colour 1 into 0, colour 1 turns colour 2 into 1, and colour 2 turns colour 0 into 2. A conversion can happen when the two particles are within the contact radius of 60, with probability 0.02 per step and pair.
  - Forces: each colour repels its own kind (-0.3), is drawn to the colour it converts (0.6) and is pushed from the colour that converts it (-0.3). The parameters are the defaults.
  - The particles stay a moving gas with no clusters: on the tuning seeds `cluster_count` is 0 on every seed and the mean speed is about 18 (17.4 to 18.1 across seeds).

Tuning seeds 1-20, measured on 2026-12-17 (commit `1aff8e1` with the uncommitted work of milestone 7 in the working tree; the same machine and build as above) with:

```text
cargo run -q --release -p gameofme-runner -- rules/cycle.toml --seeds 1-20 --steps 6000 --burn-in 1000 --population-every 10
```

| Figure | Seeds 1-20 |
|---|---|
| seeds that survived | 20 of 20 |
| `min_amplitude`, per seed | 0.351 to 0.555 (mean 0.454) |
| `min_cycles`, per seed | 20 to 25 |
| `period_steps`, per colour and seed | 177 to 231 |
| `phase` of colour 2 | 0.27 to 0.35 |
| `phase` of colour 1 | 0.56 to 0.71 |

- **Order of the peaks:** colour 2 peaks about a third of a period after colour 0, and colour 1 about two thirds: the order is 0, 2, 1. Each colour's peak is followed by the peak of the colour that converts it (2 converts 0, 1 converts 2, 0 converts 1). The verifier's runs reproduce the order: 92% of the handovers of the most numerous colour go that way.
- **Held-out seeds 101-120** (run once on 2026-12-17, after the file and the box were settled, with `cargo test --release -p gameofme-runner --test dynamic_library -- --ignored --nocapture dynamic_entries_stay_in_their_boxes_on_held_out_seeds`): 20 of 20 survived; per-seed `min_amplitude` 0.360 to 0.570; per-seed `min_cycles` 20 to 26. Every seed is inside the box. The same test on the tuning seeds printed the survival, `min_amplitude` and `min_cycles` rows of the table above.
- **The designer's confirmation runs** (the rule-designer's own runner calls; not printed by any test):
  - Seeds 201-264, the box's run: 64 of 64 survived, lowest `min_amplitude` 0.318, lowest `min_cycles` 19.
  - Seeds 301-364 at 20,000 steps: 64 of 64 survived.
- **The verifier's fresh seeds** (the verifier's own runner calls; not printed by any test): seeds 1001-1064, the box's run: 64 of 64 survived, per-seed `min_amplitude` 0.329 to 0.709, per-seed `min_cycles` 20 to 26, and a median period of about 196 steps (171 to 236). The rounds are irregular: a noisy quasi-cycle, not a clock.
- **Slow extinction** (the verifier's runs; not printed by any test). "No colour is lost" holds for the horizons above, 6,000 and 20,000 steps, and not for ever:
  - At 100,000 steps on seeds 3001-3016, seed 3012 lost colour 1 at step 59,500. Within 300 steps the field was a single colour, and it stays so: with one colour left no conversion rule can act.
  - At 300,000 steps on seeds 4001-4010 no colour was lost.
  - That is 1 loss in about 4.6 million seed-steps. To reproduce it:

    ```text
    cargo run -q --release -p gameofme-runner -- rules/cycle.toml --seeds 3012 --steps 100000 --burn-in 1000 --population-every 20
    ```

- **What `amplitude` says, and what the 0.25 limit asserts** (the verifier's runs at the box's settings):
  - `amplitude` is the highest share of a colour in the window minus its lowest, so it reports the largest round in the window, not the typical one. The typical peak-to-trough swing of a round is about a quarter of the particles (median 0.231); the reported `amplitude` is about double that (median 0.473).
  - A typical peak is about 0.45 of the particles (the median); 22% of the peaks reach 0.50. The per-seed `max_share` on the tuning seeds is 0.52 to 0.76.
  - So `min_amplitude` at least 0.25 asserts that every colour had at least one large round in the 5,000-step window. It does not assert that the rounds are typically that large.
- **The control:** with the `[conversion]` table removed, every amplitude is exactly 0.
- **Size matters** (the designer's and the verifier's runner calls, 6,000 steps; not printed by any test):
  - 300 particles in an 876x493 world (the density of the box's run): 5 of 20 seeds keep all three colours (the designer's run on seeds 1-20, which the verifier confirmed). 300 particles in a 1600x900 world: 7 of 20.
  - 2,000 particles in a 2263x1273 world (the same density), seeds 2001-2032: 32 of 32 survived, with `min_amplitude` 0.253 to 0.420 (median 0.325) against the limit of 0.25. The swing of the counts shrinks roughly with the square root of the particle count, so a larger world at this density would fail the amplitude limit.
  - 2,000 particles in a 1600x900 world: inside the box, but a different behaviour (a period of about 65 steps, and a few clusters).
  - So the box holds at its own settings (1,000 particles in 1600x900) only. It says nothing about a smaller or a larger run. The quick check that every `cargo test` runs uses 300 particles for 300 steps and asserts nothing about survival.
- **What the values do** (the box's run; the all-zero matrix is the designer's run on seeds 1-20, the rest are the verifier's; not printed by any test):
  - The oscillation does not need the forces. An all-zero matrix with the same conversion table gave 20 of 20 seeds surviving, a lowest `min_amplitude` of 0.289 and a lowest `min_cycles` of 21.
  - The self weight (the diagonal, -0.3 in the file). With a zero self weight and the rest of the matrix unchanged, seeds 1-20 all survive inside the box (amplitude 0.418 to 0.580, cycles 15 to 21, no clusters, mean speed about 14); at 20,000 steps 1 of the 20 lost a colour, still without clusters. With a positive self weight the particles freeze into many still clusters (up to 38 clusters at +0.1 and 47 at +0.3, mean speed about 0.05) and the amplitude falls to at most 0.025 and 0.015. The colour of a cluster is not measured, so "one-coloured" clumps are not claimed.
  - The contact radius is the only sharp lever. Radius 63 (1.05 times) gives about 1.2 times the cycles; radius 55 is on the limit of the box (cycles 15 to 19); radius 50 gives about half the cycles (11 to 15, outside the box on 31 of 32 seeds); radius 45 loses a colour on 4 of 32 seeds; radius 25, 30 and 40 give a survival of 0.55, 0.45 and 0.40. So the radius must be about 55 or more, not merely past `r_repel`.
  - The probability is a gentler lever: 0.03 (1.5 times) gives about 1.48 times the cycles. The period falls with the radius and with the probability, much more steeply with the radius, so it is not set by their product. More of either gives faster rounds, not larger ones.
  - In the app the contact radius cannot be edited, and `r_attract` cannot be nudged below it (60).
  - Nothing measures spatial structure. Whether the colour change travels as fronts or happens everywhere at once is not known.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - The most numerous colour changing about once a second, and a full round in roughly 3 seconds (a period of about 200 steps at 60 steps a second), irregularly.
  - The order: each colour's swell is followed by the swell of the colour that converts it. The panel lists the conversion rules as `by + from -> to`; in the line `2 + 0 -> 2` the colour written first and last converts the colour in the middle, so after that middle colour has swelled, the first one should swell next.
  - Say whether it reads as travelling fronts or as a uniform flicker. No metric can tell the two apart.
  - A gas in motion throughout, with no clumps.
  - A long watch, 15 minutes or more (about 54,000 steps at 60 steps a second), may end with the whole field in a single colour that never changes again. That is the slow extinction measured above (seen once, at step 59,500 of seed 3012), not a fault of the app. `Shift+R` restarts the same seed.

## chain

A dynamic entry with energy. Predators (colour 0), prey (1) and grass (2): a predator turns the prey it touches into predators and gains energy, a predator that runs out of energy becomes grass, and grass becomes prey after a delay. The three populations rise and fall in turn, regularly. No colour was lost within 12,000 steps on 104 seeds or within 60,000 steps on 4 seeds.

- **File:** [`chain.toml`](chain.toml)
- **Kind:** dynamic, with energy. The file is format 3 and has a `[conversion]` and an `[energy]` table.
- **Box:** `survival_fraction` at least 0.9; on every surviving seed, `min_amplitude` at least 0.2, `min_cycles` at least 11 and `starved` from 30,000 to 38,000. The run is 1,000 particles in a 1600x900 world for 12,000 steps, with the figures taken from step 1,000 on over a record every 10 steps. The box is the `chain` row of `DYNAMIC` in `crates/runner/tests/dynamic_library.rs`.
- **Mechanism:**
  - Conversion: a predator within the contact radius of 60 of a prey particle turns it into a predator with probability 0.004 per step and pair, and gains 1.5 of energy.
  - Energy: predators and grass drain 1 per second, so their energy reads as seconds; prey's drain is 0. A predator starts with 3 and becomes grass at zero. Grass starts with 4 and becomes prey at zero. Prey never starve. The particle count is fixed.
  - Forces: predators are drawn to prey (0.6) and prey are pushed from predators (-0.6); both are pushed from their own kind (-0.3); grass has an all-zero row. The parameters are the defaults.
  - The particles are a moving gas with no clusters: the mean speed is about 10.5 (10.4 to 10.6 on the tuning seeds) and `cluster_count` is at most 0.1 as a run mean.

Tuning seeds 1-20, measured on 2026-12-19 (commit `36cef32` with the uncommitted work of milestone 7 stage 2 in the working tree) with:

```text
cargo run -q --release -p gameofme-runner -- rules/chain.toml --seeds 1-20 --steps 12000 --burn-in 1000 --population-every 10
```

| Figure | Seeds 1-20 |
|---|---|
| seeds that survived | 20 of 20 |
| `min_amplitude`, per seed | 0.545 to 0.698 |
| `min_cycles`, per seed | 15 to 16 |
| `starved`, per seed | 33,515 to 34,692 |
| `converted`, per seed | 16,784 to 17,133 |
| `period_steps`, per colour and seed | 628 to 651 |
| `phase` of colour 2 (grass) | 0.37 to 0.39 |
| `phase` of colour 1 (prey) | 0.69 to 0.71 |

- **Order of the peaks:** predators, then grass about 0.37 of a period later, then prey at about 0.70. That is the order of the chain: a predator peak starves into grass, and the grass regrows into prey.
- **Size of the rounds** (from the raw counts, seeds 1-20): a typical peak (the median over all rounds) is 0.84 of the particles for predators, 0.77 for grass and 0.56 for prey. The mean shares are 0.42, 0.37 and 0.21. Predators fall to 56 particles at the lowest and prey to 2.
- **Held-out seeds 101-120** (run once on 2026-12-19, after the file and the box were settled; the designer's runner call): 20 of 20 survived; `min_amplitude` 0.539 to 0.709; `min_cycles` 15 to 16; `starved` 33,546 to 34,765. Every seed is inside the box.
- **The designer's confirmation run** (not printed by any test): seeds 201-264, the box's run: 64 of 64 survived, `min_amplitude` 0.306 to 0.713, `min_cycles` 14 to 16, `starved` 33,202 to 34,926, lowest predator count 45. Two of the 64 seeds had a `min_amplitude` below 0.4 (0.306 on seed 225 and 0.369 on seed 245).
- **Long run:** seeds 301-304 at 60,000 steps (`--population-every 20`): 4 of 4 survived, no colour at zero on any record, 89 to 90 cycles, period 645 to 649. Predators cannot come back from zero, so a much longer run may still lose them; this has not been seen.
- **What `starved` counts:** both the predators that become grass and the grass that becomes prey. A particle that goes once round the chain is converted once and starves twice, so `starved` is about twice `converted`.
- **What `amplitude` says here:** the rounds are regular, so `amplitude` (highest share minus lowest in the window) is close to the typical swing of a round: for prey a median swing of 0.55 against a reported 0.55 to 0.70. In `cycle` it is about double the typical swing.
- **The runner's figures against the raw counts** (the designer's script, 104 runs): `cycles` agrees with a count of the swings to within one or two. No colour was at zero on any record, so `survived` reads these runs correctly. In variants with probability 0.008, prey are eaten to the last one in every round and come back from grass; three such runs whose last record fell in that gap were reported as lost while predators and grass were alive. `survived` therefore under-reports for a rule set whose prey reach zero, and this entry was tuned so that they do not.
- **The control:** with the `[conversion]` and `[energy]` tables removed, every amplitude is exactly 0. (Asserted by the suite's control; not measured by the designer.)
- **Size matters less than for `cycle`** (the designer's runner calls, 12,000 steps; not printed by any test):
  - 2,000 particles in a 2263x1273 world (the same density), seeds 2001-2006: 6 of 6 survived, `min_amplitude` 0.543 to 0.656, `min_cycles` 15 to 16, period 634 to 653, `starved` 66,859 to 68,796. The swing does not shrink with the particle count; `starved` doubles with it, so the `starved` range of the box holds at 1,000 particles only.
  - 300 particles in an 876x493 world, seeds 1-20: 20 of 20 survived, `min_amplitude` 0.543 to 0.793, `min_cycles` 15 to 16. Predators fall to 9 particles and prey reach zero on some records.
- **What the values do** (the box's run on seeds 1-20; the designer's runner calls, not printed by any test):
  - The entry needs its forces. With an all-zero matrix and the same tables the particles settle into a still lattice (mean speed 0), `min_amplitude` is 0.162 to 0.335 and the period wanders from 559 to 891 steps: outside the box on some seeds.
  - Half the chase (0.3 and -0.3) stays in the box with a mean speed of about 7.3. Without the two self weights `min_amplitude` falls to 0.216 to 0.503.
  - The probability sets the depth of the rounds: 0.003 gave a `min_amplitude` as low as 0.211 on seeds 201-264; 0.0035 and 0.005 are inside the box; at 0.005 prey reach zero on some records, and at 0.008 in every round.
  - Inside the box on all 20 seeds, one value changed at a time: contact radius 55 and 65; gain 1.25 and 1.75; predator energy 2.5 and 3.5; grass delay 3.5 and 4.5; predator drain 0.9 and 1.1; grass drain 0.9 and 1.1. `starved` moved between 31,093 and 37,383 across these.
  - No lever is as sharp as the contact radius is for `cycle`. The closest to an edge are the probability downward (0.003) and the gain upward (1.75 gave a lowest `min_amplitude` of 0.322).
  - Nothing measures where a colour is or which way it moves. Whether predators visibly pursue prey is not known.
- **Seen at the window:** not yet.
- **What a person should look for:**
  - A round about every 11 seconds (a period of about 640 steps at 60 steps a second): the field mostly predators, then mostly grass, then a bloom of prey that the remaining predators eat into.
  - During the prey bloom, predators closing on prey and prey moving away from predators. Say whether it reads as pursuit or as jitter. No metric can tell.
  - Grass sitting nearly still while the other two colours move through it.
  - Whether the predator colour spreads through the prey as fronts or appears everywhere at once.
  - At the low point a few dozen predators should remain. If the field ever becomes all prey and stays so, the predators have died out, which no measured run has shown; record the seed and the time.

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
- [ ] `cargo run -p gameofme -- 1 --rules rules/herds.toml`: groups travelling together, with more than a quarter of the particles loose between them; chain or blob shapes, do the groups travel, and after several minutes has one train swallowed the rest?
- [ ] `cargo run -p gameofme -- 581 --rules rules/herds.toml`: the long watch. Around 110 to 120 s in, a group of about 300 forms briefly; it should break up within seconds and not swallow the rest. (The time assumes the title bar shows 60 steps a second.)
- [ ] `cargo run -p gameofme -- 1 --rules rules/drifters.toml`: `chasers` in slow motion; do groups dissolve, or does it look like a static lattice?
- [ ] `cargo run -p gameofme -- 1 --rules rules/boil.toml`: trains forming and breaking; is there turnover, and is it a different behaviour from `herds` (the files differ in five values, the metrics in clustered fraction only)?
- [ ] `cargo run -p gameofme -- 1 --rules rules/cycle.toml`: the dynamic entry without energy, not seen by anyone. The most numerous colour should change about once a second, a full round in roughly 3 seconds, and each colour's swell should be followed by the swell of the colour that converts it (the panel lists the conversion rules as `by + from -> to`); does it read as travelling fronts or as a uniform flicker? (The times assume the title bar shows 60 steps a second.)
- [ ] The same command, left running for 15 minutes or more: the field may end in a single colour that never changes again. That is the slow extinction of the `cycle` section (measured once, at step 59,500 of another seed), not a fault of the app; record whether and when it happened.
- [ ] `cargo run -p gameofme -- 1 --rules rules/chain.toml`: the energy entry, not seen by anyone. Watch for two minutes (about ten rounds). The field should turn mostly predators, then mostly grass, then a bloom of prey, about every 11 seconds. Do predators close on prey and prey move away, or is it jitter? Does grass sit still? Does the predator colour spread as fronts or everywhere at once? (The times assume the title bar shows 60 steps a second.)
- [ ] `cargo run -p gameofme -- 225 --rules rules/chain.toml`, for two minutes: the fresh seed with the smallest swing measured (`min_amplitude` 0.306 over its first 12,000 steps, about 3 minutes). Record whether the rounds look visibly shallower than on seed 1.

## Targets not in the library

The design of the static library (`docs/design/05-rule-library.md`) named twelve targets.
Nine became the static entries and three were rejected. Their files and the designers' notes
are in `docs/design/05-rejected/`. The figures in this section come from the designers' and
the orchestrator's reports and are not in the test's output. The first
verifier pass (2026-12-13) measured the `crawlers` and `comets` figures again and they
reproduce.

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
- **pulse** (a rule set whose speed or clustering swings in time). A probe with no box.
  Rejected. The bar was a spread of speed over a run's samples of at least 0.4 of its mean on
  every one of seeds 1-8. Of 29 candidates the best reached it on 4 of 8 seeds, and its mean
  speed was still rising between windows (by up to 2.3 times) as its bodies merged. Every
  other family that cleared the bar in one window was frozen, a steady train or at rest in a
  later one, and a dying run keeps a high ratio because its mean shrinks with its spread. So
  an oscillation of speed or clustering cannot be certified without a metric computed from
  their time series, which the runner's report does not keep. (That was written for the
  static library and is still true of speed and clustering. Since milestone 7 the runner
  keeps a time series of the colour counts on request, and the dynamic entries `cycle` and
  `chain` oscillate in those; that is a different thing from this target, whose particles
  keep their colour.)

## What the metrics cannot see

The static boxes use three numbers. These are the things the designers needed and could not
measure, and they are why every entry still needs a person at the window. The dynamic
entries add one more, where the colours are, which is in the first item:

- **Colour.** The colour composition of a cluster, or how segregated the colours are. "Mixed",
  "land only" and "side by side in bands" are all unverified for this reason. For `cycle`
  and `chain`, the population figures count each colour and do not say where it is, so
  travelling fronts and a change everywhere at once read the same.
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
- **Anything computed from the time series of speed or clustering.** A period, an
  autocorrelation, a trend. The late / standard ratio is the only such figure the static
  test has. (The population figures of a dynamic entry are computed from a time series, of
  the colour counts only.)
- **The difference between `frost` and the spawn.** Both read zero clusters; a measure of how
  regular the spacing is would separate them.
