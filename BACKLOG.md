# Milestone backlog

Each milestone advances the simulation and introduces one agentic technique and one harness
feature, so the three project goals move together. Milestones are in dependency order. Work on
one at a time; the architect breaks the current one into tasks when it starts.

Status values: `done`, `in progress`, `next`, `planned`. Later milestones are deliberately
loose and get refined when they come up.

| # | Milestone | Status |
|---|---|---|
| 0 | Scaffold | done |
| 1 | Simulation core | done |
| 2 | Rendering | done |
| 3 | Spatial hash | done |
| 4 | Rule files, headless runner and metrics | done |
| 5 | Rule library | in progress |
| 6 | Interactive controls | planned |
| 7 | Dynamic rules | planned |
| 8 | Adaptive rules | planned |
| 9 | Evolution | planned |

## 0. Scaffold (done)

Workspace with `crates/sim` and `crates/app` on Bevy 0.20, `CLAUDE.md`, six agent definitions.

## 1. Simulation core (done)

Design, working answers and post-verification amendments: `docs/design/01-sim-core.md`.

Particles, a rule set (interaction matrix plus parameters), the piecewise-linear force, a
toroidal world, seeded spawning and a fixed-timestep `step`, all in `crates/sim`. Neighbour
search is the naive all-pairs loop; correctness comes before speed.

- **Done when:** two runs with the same seed, rule set and step count give identical state;
  tests cover the force at each radius boundary, wrapping across an edge, and zero and one
  particle; no NaN with extreme parameters.
- **Agentic technique:** the full pipeline for the first time: architect, implementer,
  verifier, reviewer, with the main session orchestrating.
- **Harness feature:** shared log and path claims across those agents; read the log afterwards
  to see what each one recorded.

## 2. Rendering (done)

Design: `docs/design/02-rendering.md`. Closed on 2026-12-10: a person ran the 12-item window
checklist (design section 3.2) and confirmed every item, and the reviewer found nothing
blocking.

Left from the review, none of it urgent; pick up when the app is next touched (milestone 6):

- Zooming and dragging in the same frame pans by the pre-zoom scale for that one frame,
  because Bevy recomputes the projection area in `PostUpdate`. It does not accumulate.
- `main.rs` wiring has no automated test: passing the wrong seed or dropping a plugin would
  pass the suite. Extracting `fn build_app(seed) -> App` would make it testable.
- The pan-under-zoom test sets the projection area by hand, so only the window proves that
  Bevy fills it in before the camera system reads it.

Draw the core's particles in the Bevy app, coloured by species, stepping at a fixed rate
independent of frame rate. Pan and zoom.

Moved ahead of the spatial hash so there is something to look at early; watching it move is
also the best check that the force model behaves as intended.

- **Done when:** the app runs a built-in rule set at a steady frame rate with about a thousand
  particles (the all-pairs search limits the count until milestone 3), and a person confirms
  it looks right.
- **Agentic technique:** human-in-the-loop verification. Agents cannot see the window, so the
  verifier must state exactly what a person should look for.
- **Harness feature:** a project skill that launches the app, so "run it" is one command for
  people and agents.

## 3. Spatial hash (done)

Design, measured benchmark and verification results: `docs/design/03-spatial-hash.md`. Closed
on 2026-12-10: the verifier found no bug (33 of 36 mutations killed, the rest explained) and
the reviewer found nothing blocking. Step time with the grid: 1.1 ms at 1k, 5.5 ms at 5k and
22 ms at 20k particles at the app's density, against 4.3 ms, 120 ms and 2.1 s for all-pairs.

Outcome of the carried-over bullets below: an axis with fewer than 3 cells collapses to 1, so
no neighbour is visited twice; unusable radii and tiny counts fall back to an all-pairs loop,
with the cell count capped; cells are 0.1% wider than `r_attract` (the exact-fit failure was
never reproduced, even with the margin removed); the traversal merges ascending per-cell
lists with no scratch buffer; `set_rules_radius_reaches_prepare` exists; the matrix row is
fetched once per particle, which measured 8.5% to 10% faster.

Left over, none of it urgent:

- No test distinguishes `f64` from `f32` cell-index arithmetic; `f64` is a reasoned choice.
- Tests and the benchmark read the layout from a second grid prepared with the same inputs,
  because `Simulation` has no accessor for its search. Sound while the layout depends only on
  world size, count and radius; add `Simulation::search()` if the layout ever becomes stateful.
- `huge_world_matches_all_pairs` proves the cell-count cap only; at that scale `f32` cannot
  put interacting particles in different cells.
- The benchmark's grid median covers more steps than its all-pairs median (300 against 60 at
  1k), so the speed-up column compares slightly different clustering states.
- A squared-distance pre-check before the step's square root would speed up both searches and
  keep exactness; about 60% of grid candidates are out of range.
- The app still runs 1,000 particles. The grid sustains roughly 2,000 to 3,000 in the
  1600x900 world; raising the default changes the picture and needs a person at the window.
- Nobody has looked at the window since the grid became the default. The twin test says the
  states are identical; a glance at the step rate in the title bar would confirm the rest.

Replace all-pairs neighbour search with a wrapped spatial hash grid. Keep the naive version as
a test oracle.

- **Done when:** the grid and the naive search give the same state for the same inputs over
  many seeds; a benchmark shows the step time at 1k, 5k and 20k particles.
- **Carried over from the milestone 1 review**, for the architect:
  - The step asserts (debug builds) that candidates arrive in strictly ascending index order.
    A wrapped grid with fewer than 3 cells on an axis visits a neighbour more than once, which
    happens whenever `r_attract` exceeds a third of the world.
  - `prepare` cannot fail but receives radii of 0, `f32::MAX`, larger than the world, or tiny
    in a huge world. The grid must cap its cell count and degrade to all-pairs behaviour.
  - Make the cell size slightly larger than `r_attract`. With an exact fit, rounding in the
    cell index can file a particle one cell away from a true neighbour's reach. This is
    reasoned from the arithmetic, not reproduced.
  - `for_each_candidate` takes `&self`, so the grid has no scratch buffer for sorting.
    Merging per-cell lists that are each filled in ascending order needs none.
  - Add a test that changing `r_attract` through `set_rules` reaches `prepare`.
  - If the benchmark shows the bounds check in `RuleSet::weight`, fetch the matrix row once
    per particle through a crate-private accessor; keep the public method checked.
- **Agentic technique:** differential testing as verification. The verifier checks a new
  implementation against a trusted slow one instead of reasoning about it.
- **Harness feature:** hooks. Run `cargo fmt` and clippy automatically after edits, so agents
  cannot forget.

## 4. Rule files, headless runner and metrics (done)

Design, measurements and verification results: `docs/design/04-rule-files-runner.md`. Built,
verified and reviewed on 2026-12-11. Closed on 2026-12-12: a person confirmed at the window
that `rules/sample.toml` draws exactly three colours, that `R` keeps the file's rules on the
next seed, and that `still.toml` draws two colours coming to rest. The step rate with a rule
file was not reported.

Outcome of the carried-over bullets below: `SimError` names the field, value, row and column;
rules from a file never share the spawn's RNG stream, and `Simulation::from_seed` is the one
builder; `spawn_uniform` returns `TooManyParticles` instead of panicking; `World::new` and the
timestep reject subnormals; reproducibility stays "same build and machine" (no `libm`).

Left over, none of it urgent:

- **Metric names.** `largest_cluster_fraction` is the largest connected group even when it is
  below the minimum cluster size, and `mean_cluster_size` averages in zeros for samples with
  no clusters. Rename or redefine before a fitness function depends on them (milestone 8/9).
- **Cost.** `measure` is an all-pairs pass when the link radius is large against the world,
  and the step is quadratic in particle count at a fixed world size. `--steps` is capped;
  particles times steps is not.
- **Loader.** A named pipe with no writer blocks in `open`. A hostile file under the 4 MiB
  cap can use about 160 MB while parsing.
- **App.** A non-UTF-8 argument panics; `--help` is reported as an unknown flag with the usage
  line. No automated test shows that `main` passes the loaded rules to the plugin; only the
  window does.
- **Runner as a library.** `Report` keeps aggregates only, not the time series; a worker panic
  propagates as a panic; a failed build of one seed does not stop the others early.
- **Cluster defaults** rest on random rule sets at one density and one world shape.

A file format for rule sets, a loader, and a command-line runner that steps a rule file for N
steps over several seeds and prints metrics as JSON. First metrics: mean speed, kinetic
energy, cluster count, cluster size distribution.

- **Done when:** one command takes a rule file and prints reproducible metrics; the app loads
  the same files.
- **Carried over from the milestone 1 review**, for the architect:
  - `SimError` variants carry no detail, so a loader cannot say which value was bad.
  - Spawning and `RuleSet::random` share one RNG stream in the examples, so the random rule
    set for a seed changes with the particle count. Draw rules first or use separate seeds.
  - `spawn_uniform` panics or aborts on an absurd particle count; use `try_reserve_exact`
    before the count comes from a command line.
  - `World::new` and `dt` accept subnormal values that `Params` now rejects.
  - Determinism is guaranteed for one build on one machine only (`exp` in `damping`). Decide
    whether saved results must reproduce across machines; if so switch that call to `libm`.
- **Agentic technique:** building tools for agents. The runner is the feedback loop that lets
  an agent judge behaviour without a person.
- **Harness feature:** permissions. Allow-list the runner and the cargo commands so agents
  work without prompts.

## 5. Rule library (built; second verification, review and window check pending)

Design: `docs/design/05-rule-library.md`. Index of entries and figures: `rules/LIBRARY.md`.
Built on 2026-12-12: nine entries in `rules/` (`frost`, `droplets`, `continents`,
`archipelago`, `hot-gas`, `chasers`, `herds`, `drifters`, `boil`), each with a box of metric
ranges in `crates/runner/tests/rule_library.rs`. The implementer's full-size run passed for all
nine on seeds 1-8 (steps 2,000 and 8,000) and on held-out seeds 101-108. Three targets did not
make it (`crawlers`, `comets`, and the `pulse` oscillation probe); their files and the
designers' notes are in `docs/design/05-rejected/`.

### Where this stands (2026-12-13, work paused overnight)

Uncommitted in the working tree: `rules/herds.toml` (retuned), `crates/runner/tests/rule_library.rs`
(test gaps closed), `crates/runner/tests/verifier_rule_library.rs` (new), `CLAUDE.md` and
`.claude/settings.json`. The harness log under task `rule-library` has the detail (#1337 first
verifier pass, #1352 implementer, #1397 rule-designer, #1417 and #1428 second verifier pass).

Done today:

- **First verifier pass.** Eight entries hold on a third seed set, at 20,000 steps and on wide
  seed surveys; the figures matched `rules/LIBRARY.md` 45 of 45. `herds` failed: on the late
  run about 1 unseen seed in 25 exceeded the speed ceiling when a fast train formed.
  `boil` is not fragile on seeds (0 of 256 under its floor). Knife edges under 0.05 weight
  nudges: `continents` depends on exact symmetry of its weights, `boil` is narrow in its
  previous-colour weight.
- **`herds` retuned** by a rule-designer: next 0.6 to 0.9, `r_peak` 50 to 30, `force_strength`
  100 to 66, friction 2.0 to 1.6. By the designer's runs: 0 of 128 unseen seeds out of the box
  on the late run, no train in 200,000 steps, and all six class-wide 0.05 nudges pass. Its
  thin margins are on the previous-colour weight: clustered fraction 0.606 against the floor
  of 0.60 at -0.05, speed 27.4 against the floor of 25 at +0.05.
- **Test gaps closed** by an implementer: rules 1 to 4 are pure functions applied through
  `check_run`, with 11 new fast tests; the directory test rejects stray files, wrong-case
  extensions and subdirectories.
- **Second verifier pass, checks 1 to 3 of 7, then stopped for the night.** Workspace tests,
  clippy and fmt clean. Full-size suite passes (504.7 s) with the new `herds`; the other eight
  entries' rows are character-identical to `rules/LIBRARY.md`, so the refactor measures what
  the old code measured. Each of rules 1 to 5 can still fail the full-size tests.

To do before this milestone closes, in order:

- **Finish the second verifier pass (verifier agent).** Not yet run by anyone but the
  rule-designer:
  - new `herds` on unused seeds 501-628, late and standard: seeds outside the box, and the
    box, spread rule and clustered-fraction range per block of eight;
  - one 200,000-step run on four seeds, looking for a transient train (the old file reached
    instantaneous speed 81 to 108 and largest cluster 0.37 to 0.55);
  - class-wide previous-colour nudges of 0.05 on 64 seeds each way, and 0.10 on 32, to say
    how far the cliff is. A 16- or 32-seed check missed a 1-in-20 event twice during the
    retune, so use many seeds;
  - `herds` against `boil`: does the clustered-fraction range still clear `boil`'s box, and
    does the description still fit (about 27% of particles are now unclustered).
  - Give every command a timeout. The machine suspends background jobs between an agent's
    tool calls; wrap long runs in `caffeinate -i`.
- **Left open by the first pass, to record or fix:**
  - `continents`: rule 5 computes no ratio below 5 clusters, so a variant that coarsens from
    4 bodies to 2 passes every rule. The present file shows no drift.
  - Swapping two entries' boxes is invisible to the fast tests; only the full-size held-out
    run catches it. The glue in `run_library` (`Figures::of`, the `max_speed` passed, the
    `check_drift` call) is likewise covered at full size only.
  - Path claims in the harness: `harness_claim` reports a claim and `harness_release` then
    reports zero released, seen by three agents. Treat claims as unreliable until checked.
- **Review (reviewer agent)** the whole diff cold.
- **Window (a person).** `herds` was retuned on 2026-12-13: its groups are smaller and looser
  than before, and whether they still read as herds that travel is not measured. Open each of
  the nine entries; the checklist and commands are in
  `rules/LIBRARY.md`. In particular: do `herds` and `boil` look like different behaviours
  (they differ by one weight); is a `continents` body a landmass or a dot, and does the app
  hold 60 steps a second with it; are `droplets` clumps colour-mixed; does `archipelago` keep
  sea out of its islands. No description claim about colour, direction or group lifetime is
  measured.
- **Documents.** The `herds` section of `rules/LIBRARY.md` is stale (old weights, old figure
  table, the "one step from a late runaway" note), and so is the `boil` section's line calling
  `boil` "the herds chain (self 0.15, next 0.6, r_attract 85) plus one flee weight". New `herds`
  rows from the full-size run are in harness entry #1417. Design section 8 (results), an
  amendment to section 2.2 for rule 5 and the held-out speed cap, and section 2.7 (it says
  the held-out test checks rules 1 and 2; it checks 3 as well); the `pulse` line in
  `rules/LIBRARY.md` (still "result pending");
  `CLAUDE.md`; `.claude/agents/rule-designer.md` (the three named runs, the held-out seeds,
  the drift ratio, and that the 300-particle search under-reads clustering).
- **Metric gaps to record for later milestones:** colour segregation, direction of motion,
  cluster lifetime, cluster extent, fraction of particles at the speed cap, and any figure
  from the time series (the `pulse` probe could not certify oscillation without one).


A collection of original rule sets, each with a short description of the behaviour it produces
and the metrics that characterise it.

- **Done when:** at least eight rule sets with distinct, documented behaviour, each stable
  across seeds.
- **Agentic technique:** parallel fan-out. Several `rule-designer` agents each pursue a
  different target behaviour at once.
- **Harness feature:** worktrees, so parallel agents do not edit the same checkout.

## 6. Interactive controls

Edit the matrix and parameters live in the app, randomise, switch between library rule sets,
and save the current rule set to a file.

- **Done when:** a rule set tuned by hand in the app can be saved and then scored by the
  headless runner.
- **Agentic technique:** an orchestrator that cannot edit, launched with
  `claude --agent orchestrator`, to compare enforced delegation with guided delegation.
- **Harness feature:** agent definitions as the main session, and scoped tool lists.

## 7. Dynamic rules

Rules that change during a run instead of staying fixed: for example weights that vary with
time, with local density, or with per-particle state such as energy or age. The design is open
and starts with a research and architecture pass.

- **Done when:** at least one dynamic mechanism is expressible in a rule file, is still
  deterministic, and produces behaviour no static rule set in the library shows.
- **Agentic technique:** research before design. Several researchers survey prior work in
  parallel and the architect weighs their reports.
- **Harness feature:** to be chosen when the milestone starts.

## 8. Adaptive rules

Close the loop inside a run: the simulation measures itself and adjusts its own rules toward a
target, such as holding cluster count in a range.

- **Done when:** a run started from a poor rule set reaches and holds a stated metric target.
- **Agentic technique:** evaluator and optimiser. One agent proposes a controller, another
  scores it, and they repeat.
- **Harness feature:** to be chosen when the milestone starts.

## 9. Evolution

A population of rule sets, mutated and recombined, scored by the headless runner and selected
over generations. Decide between a fixed fitness function and novelty search.

- **Done when:** an unattended run of many generations yields rule sets that score better than
  the hand-made library on the chosen measure, and the best ones are saved to it.
- **Agentic technique:** long-running unattended work, and the comparison between evolution
  driven by plain code and evolution with an agent in the loop proposing mutations.
- **Harness feature:** scripted workflows and scheduled runs.

## Open decisions

Defaults were set so work could continue. None has been confirmed by the user.

- **Reproducibility.** Runs are identical on one build and machine only, not across machines.
  Kept in milestone 4. If this must change, write a small `exp` in the core before milestone 5
  records metric values; it alters every seed's state in the last bits.
- **Run settings in rule files.** Not included; world size and particle count are runner
  flags, echoed in the JSON. An optional `[run]` table could carry suggested settings.
- **Same spawn with and without a rule file.** Left different: the random mode draws its
  weights before spawning. Aligning them would change the default picture for every seed.
- **Cluster definition.** All colours together, linked below `0.75 * r_repel`, at least 10
  particles.
- **Spawn colours.** Random per particle, so counts per colour vary slightly by seed.
- **Overlapping particles.** Two at exactly the same point exert no force on each other.
- **Rendering defaults.** No pause key yet, and dots at an edge are not repeated on the
  opposite side.

Closed: **matrix orientation.** The architect read the reference project's force loop in
milestone 4; its rows are the moved particle, the same as our `weight(subject, other)`.
