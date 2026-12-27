# Milestone backlog

Each milestone advances the simulation and introduces one agentic technique and one harness
feature, so the three project goals move together. Milestones are in dependency order. Work on
one at a time; the architect breaks the current one into tasks when it starts.

Status values: `done`, `in progress`, `built` (developed and tested, batch verification
pending), `next`, `planned`. Later milestones are deliberately
loose and get refined when they come up.

| # | Milestone | Status |
|---|---|---|
| 0 | Scaffold | done |
| 1 | Simulation core | done |
| 2 | Rendering | done |
| 3 | Spatial hash | done |
| 4 | Rule files, headless runner and metrics | done |
| 5 | Rule library | built |
| 6 | Interactive controls | done |
| 6b | Blob render mode (metaballs) | planned |
| 7 | Dynamic rules | built |
| 7b | Web build | planned |
| 8 | Adaptive rules | built |
| 9 | Evolution | in progress |
| 10 | Second engine (soft bodies), exploratory | planned |
| V | Batch verification, run when the user says so | in progress |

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

Left from the review. All three were closed in the code by milestone 6 (2026-12-15), by
tests; none has been confirmed at the window:

- Closed: zooming and dragging in the same frame panned by the pre-zoom scale for that one
  frame, because Bevy recomputes the projection area in `PostUpdate`. `camera::world_per_pixel`
  now computes the figure from the window size and the scale after this frame's zoom; a test
  scrolls and drags in one frame.
- Closed: `main.rs` wiring had no automated test. `setup_from_args` and `add_game` were
  extracted, and a headless test builds the whole game with a seed and the sample rules and
  finds the seed, the rules, one camera, one particle mesh and one panel.
- Closed: the pan-under-zoom test set the projection area by hand. The camera no longer reads
  the stored area for its `AutoMin` projection, and the test helper that faked it is deleted.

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
- **App.** Closed by milestone 6 (2026-12-15), all three. A non-UTF-8 argument used to panic:
  the arguments are now read with `args_os`, and it gives one `error:` line and exit code 1.
  `--help` used to be an unknown flag: `--help` and `-h` now print the usage and the key list
  and exit 0 before any window. No test showed that `main` passes the loaded rules to the
  plugin: `main` now only calls `setup_from_args` and `add_game`, and a headless test follows
  a `--rules` value through both into `SimState`.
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

## 5. Rule library (built, verified and reviewed; window check pending)

Design and results: `docs/design/05-rule-library.md` (results in its section 8). Index of
entries and figures: `rules/LIBRARY.md`.
Built on 2026-12-12: nine entries in `rules/` (`frost`, `droplets`, `continents`,
`archipelago`, `hot-gas`, `chasers`, `herds`, `drifters`, `boil`), each with a box of metric
ranges in `crates/runner/tests/rule_library.rs`. Three targets did not make it (`crawlers`,
`comets`, and the `pulse` oscillation probe); their files and the designers' notes are in
`docs/design/05-rejected/`.

### Where this stands (2026-12-15)

Everything through `f528929` is committed and pushed. The closing documents pass (2026-12-15)
is in the working tree, uncommitted: the texts below were brought into line with the files and
the measurements, the full-size tests now use one worker per seed, and the verifier's one-off
test file became a regression test inside `rule_library.rs`. The harness log under task
`rule-library` has the detail (#1337 first verifier pass, #1352 implementer, #1397
rule-designer, #1417 to #1470 second verifier pass, #1478 reviewer).

Done:

- **First verifier pass (2026-12-13).** Eight entries hold on a third seed set, at 20,000
  steps and on wide seed surveys; the figures matched `rules/LIBRARY.md` 45 of 45. `herds`
  failed: on the late run about 1 unseen seed in 25 exceeded the speed ceiling when a fast
  train formed. `boil` is not fragile on seeds (0 of 256 under its floor). Knife edges under
  0.05 weight nudges: `continents` depends on exact symmetry of its weights, `boil` is narrow
  in its previous-colour weight.
- **`herds` retuned** by a rule-designer (2026-12-13): next 0.6 to 0.9, `r_peak` 50 to 30,
  `force_strength` 100 to 66, friction 2.0 to 1.6.
- **Test gaps closed** by an implementer: rules 1 to 4 are pure functions applied through
  `check_run`, with fast tests on each side of every limit; the directory test rejects stray
  files, wrong-case extensions and subdirectories.
- **Second verifier pass, finished 2026-12-15.** The retuned `herds` is stable in its box,
  and no box needed changing.
  - Workspace tests, clippy and fmt clean. The full-size suite passes with the new `herds`;
    the other eight entries' rows are character-identical to `rules/LIBRARY.md`. Each of
    rules 1 to 5 can still fail the full-size tests.
  - `herds` on unused seeds 501-628: 0 of 128 outside the box on the standard run and on the
    late run.
  - `herds` for 200,000 steps on four seeds: no train. Highest sample speed 66.6, largest
    sample cluster 0.303; partial merges break up within 140 steps. (The old file reached
    81 to 108 and 0.37 to 0.55.)
  - `herds` under class-wide nudges of its previous-colour weight: 0.05 either way passes on
    64 seeds, with margins of 0.011 on the clustered floor (at -0.05) and 3.9 on the speed
    floor (at +0.05). At -0.10, 31 of 32 seeds fall under the clustered floor (0.52 to
    0.60); at +0.10 a train comes back on 1 of 32 (speed 128.9, largest cluster 0.60).
  - `herds` against `boil` on the same 128 seeds: clustered fraction 0.684 to 0.768 against
    0.375 to 0.476, so the boxes hold them apart; speed and cluster count overlap completely.
    About 28% of `herds` particles are outside groups, 15% alone.
- **Review (2026-12-15)** of the whole diff, cold: nothing blocking. Its notes for later are
  under "Left open" below.
- **Documents.** `rules/LIBRARY.md` (the `herds` and `boil` sections, the header, the `pulse`
  line, the checklist), the descriptions of `herds`, `hot-gas`, `droplets` and `boil`, the
  design (status, sections 2.2, 2.7 and 8), `CLAUDE.md` and `.claude/agents/rule-designer.md`.

To do before this milestone closes, in order:

- **Window (a person).** Nobody has looked at any of the nine entries. Open each one; the
  checklist and commands are in `rules/LIBRARY.md`. In particular:
  - `herds` was retuned on 2026-12-13: its groups are smaller and looser than before, and
    whether they still read as herds that travel is not measured. The checklist has a seed
    and a time at which a large group forms briefly and should break up.
  - Do `herds` and `boil` look like different behaviours? The files differ in five values
    (next, previous, `r_peak`, `force_strength`, friction) and the metrics in clustered
    fraction only.
  - Is a `continents` body a landmass or a dot, and does the app hold 60 steps a second with
    it; are `droplets` clumps colour-mixed; does `archipelago` keep sea out of its islands.
  - No description claim about colour, direction or group lifetime is measured.
- **The closing commit,** when the user asks: the documents pass, then the milestone's status
  here and in `CLAUDE.md`.

Left open, to record or fix in a later milestone:

- `continents`: rule 5 computes no ratio below 5 clusters, so a variant that coarsens from
  4 bodies to 2 passes every rule. The present file shows no drift.
- Swapping two entries' boxes is invisible to the fast tests; only the full-size held-out
  run catches it. The glue in `run_library` (`Figures::of`, the `max_speed` passed, the
  `check_drift` call) is likewise covered at full size only.
- Path claims in the harness: `harness_claim` reports a claim and `harness_release` then
  reports zero released, seen by three agents. Treat claims as unreliable until checked.
- From the review:
  - No fast test steps any library entry. `cargo test` stays green if a change in
    `crates/sim` moves every entry out of its box; only the ignored full-size suite sees it.
    Run that suite when `crates/sim` or `rules/` changes.
  - Rule 3 (not the speed cap) can be satisfied by raising `max_speed`; nothing bounds it
    for an entry. All nine use 200.
  - `frost`'s box accepts any rule set that ends at rest with nothing clustered.
  - Rule 5 does not cover clustered fraction.
  - The index text (the "Box" lines of `rules/LIBRARY.md`) is copied by hand from `TARGETS`
    and untested; it agrees today, 9 of 9.
  - The boxes live in test code and must become data before milestone 9 scores against them.
  - `archipelago`: held-out speed maximum 1.781 against the at-rest limit of 3.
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

## 6. Interactive controls (done)

Started on 2026-12-15 while milestone 5 waits for its window check. The design is
`docs/design/06-interactive-controls.md`; where the code departs from it is listed in the
design's amendment "2026-12-15, as built". On 2026-12-15 the user took the default on all six
open questions in its section 5: keyboard and the built-in text panel with no UI crate,
`saved-rules/` ignored by git, `R` unchanged until the first edit, the runner as a
dev-dependency of the app's tests, the proposed step sizes, and a directory scan for the
library. The milestone is native only; the web build is milestone 7b. Implementation was run
from a session started with `claude --agent orchestrator`
(`.claude/agents/orchestrator.md`).

Built, verified and reviewed on 2026-12-15; the code is in the working tree, uncommitted.
Closed on 2026-12-15: a person ran the app, looked at the window and reported "ok, controls
work". The 16 items of the window checklist in section 3.2 of the design were not reported
one by one. This look does not cover the nine library entries of milestone 5.

What was built (design section 4, tasks 1 to 6):

- A text panel at the top left showing the matrix, the six parameters, the cursor, a status
  line and the keys; keys to move the cursor and nudge a value on a decimal grid, draw new
  random weights (`N`), step through the library (`]` and `[`), save (`S`), pause (`Space`),
  single-step (`.`), restart with the same seed (`Shift+R`) and hide the panel (`H`).
  `cargo run -p gameofme -- --help` lists them.
- The `Host` trait (`crates/app/src/host.rs`) as the one platform seam, with `NativeHost` and
  a test-only `MemoryHost`. `load_dir`, `render_numbered` and `save_numbered` in
  `crates/rules`. Nothing changed in `crates/sim`.
- Saves go to `saved-rules/<base>-NNN.toml`, git-ignored, never overwritten.
- The window title's step rate now detects a restart by `SimState::generation`, not by a
  changed seed, so a same-seed restart does not produce a wrong reading.
- The leftovers of milestones 2 and 4 that touch the app are closed; see those sections.
- **Pause and single step: decided and built now** (design 2.8), with the app's own `paused`
  flag in `SimState` and not `Time<Virtual>::pause`. `FixedUpdate` keeps running during a
  pause, so there is no burst of steps on resume.

Verification and review (from the verifier's and reviewer's reports in the harness log, task
`interactive-controls`, #1724 to #1744):

- The "done when" is proved headlessly: a rule set nudged and saved through key presses was
  scored by `gameofme-run`, with byte-identical JSON on a second run. A test in the app does
  the same in-process through `gameofme_runner::run`.
- `panel_model` in release: 0.0099 ms at 6 colours and 0.0144 ms at 256, against the design's
  bar of 0.1 ms.
- The reviewer found nothing blocking. The verifier found three defects, which went to a fix
  round: the panel showed a `--rules` file stem raw (non-ASCII, a line break); a pending
  discard of unsaved edits survived `R`, `Shift+R`, `Space` and `.`; and `save_numbered`
  rendered the file once per number already taken. All three changes are in the code and are
  described in the design's "as built" amendment.

Known and deferred:

- A rule file whose stem is longer than about 246 bytes loads but cannot be saved: the save's
  file name is too long. The status line reports it.
- Nudging a value up and back down leaves `(edited)` set, and so leaves the unsaved-edits
  guard armed.
- A failed restart (`R`, `Shift+R`) is logged with `error!` but not shown on the status line.
  It is not expected to happen: the same config already built once.
- `=`, `-`, `[` and `]` are physical key positions, so the legends differ on non-US keyboards.
- A loaded parameter far above its limit stays put on "up" (an edit never moves a value
  further out of range); "down" brings it to the limit.
- `SimState::tweak_rules` accepts a rule set with more colours than the simulation has; the
  core refuses only fewer. No key can reach it: a nudge keeps the colour count.
- `help_text` names `saved-rules/` and `PATH` from platform-free code; the web milestone must
  move that wording behind the host.
- Not tested: `save_numbered` removing its file after a failed write, two programs saving at
  once, the camera's fallback for a scaling mode other than `AutoMin`, and `Space` and `.` in
  one frame.

Edit the matrix and parameters live in the app, randomise, switch between library rule sets,
and save the current rule set to a file.

- **Done when:** a rule set tuned by hand in the app can be saved and then scored by the
  headless runner.
- **Agentic technique:** an orchestrator that cannot edit, launched with
  `claude --agent orchestrator`, to compare enforced delegation with guided delegation.
- **Harness feature:** agent definitions as the main session, and scoped tool lists.

## 6b. Blob render mode (metaballs)

Asked for by the user on 2026-12-15, in a brainstorm about making the picture prettier. Kept
as 6b so that the numbers of milestones 7 to 9 do not move; where it sits in the order
against milestone 7 has not been decided by the user. Nothing is designed or built.

An optional way to draw the simulation in which a cluster of particles reads as one amoeba:
every particle adds a soft field to an offscreen texture, and a second pass thresholds the
field into bodies with a membrane that bulges, pinches off and fuses as the particles move.
A key cycles the render modes; the plain dots stay the default, because blobs hide single
particles and exact species and the dots are what rule tuning needs.

- **Scope:** `crates/app` only. Nothing changes in `crates/sim`, the rule files or the
  metrics; a render mode is not part of a rule set.
- **Likely first step inside it:** draw particles as quads shaped by a fragment shader (soft
  round discs, optionally additive glow and a stretch along the velocity). The blob mode
  needs that pipeline anyway, and it gives a "glow" mode on the way.
- **Constraints known now:**
  - It must work in the browser (WebGL2). See the research below: the approach is supported
    by the source as read, and nothing has been run.
  - The field radius is in world units, so blobs keep their shape under zoom.
  - Any animation is driven by the simulation's step count, not wall time, so pause and
    single-step freeze the picture.
  - Agents cannot see the window. Tests can cover geometry and shader inputs only; a person
    judges the look.
- **Research (2026-12-15),** a researcher's reading of the locked sources (bevy 0.20.1, wgpu
  30.0.2, glow 0.17.0). Nothing was compiled or run, natively or in a browser; the full
  report is in the harness log, task `render-polish`.
  - Read in the source:
    - No new Cargo feature is needed. The app uses Bevy's default features, which already
      include `webgl2`, custom 2D materials and bloom. Do not enable `webgpu`: it overrides
      `webgl2`.
    - A custom `Material2d` has no additive mode (`AlphaMode2d` is opaque, mask or blend).
      Additive blending is set in `Material2d::specialize`, on the pipeline's colour target.
    - The offscreen pass is a second `Camera2d` with a lower `order`, a `RenderTarget::Image`
      component and its own `RenderLayers` layer; Bevy's `pixel_grid_snap` example does
      this. A second material on a quad samples the image for the main camera.
    - `Rgba16Float` can be rendered to, blended and filtered on WebGL2 when the browser has
      `EXT_color_buffer_float`. Without it, pipeline creation is an error, not a fallback.
    - The largest texture side on WebGL2 is 2048.
    - Shaders can be embedded in the binary with `embedded_asset!`, so no assets directory.
    - Bevy 0.20 preprocesses shaders with WESL: a shader that imports Bevy's types must be a
      `.wesl` file; plain `.wgsl` without directives still loads.
    - The particle quads need a UV attribute for the fragment shader to know the distance
      from the centre.
  - Suggested by the researcher, for the architect to weigh:
    - Size the field texture to the world, not the window (1 to 2 texels per world unit,
      1600x900 up to 2048x1152), so no resize handling is needed.
    - Check `Rgba16Float` support at start-up and keep the dots when it is missing.
    - An 8-bit target would saturate in dense clusters and band at the edges.
    - Keep the new plugin out of the headless test setups, which have no render world.
  - Not determined:
    - What Bevy does when the pipeline error occurs (log, panic or skip).
    - How common the extension is on phones.
    - The import path of Bevy's `VertexOutput` from our shader.
    - The cost of two passes at about 3,000 particles.
    - Whether the wasm check still passes with the change.
  - A real browser test is the only way to settle the WebGL2 questions, and no web build
    exists until milestone 7b. Either the 7b spike (W0) comes first, or this milestone
    closes on the native window with the browser unconfirmed.
- **Other ideas from the same brainstorm, not committed:** fake sphere shading, trails by
  frame feedback, colour by speed or local density, a better palette and background.
- **Done when:** to be set when the milestone starts; at least, a person at the window
  confirms that clusters read as merging and splitting bodies, the dots mode is unchanged,
  and the wasm check still passes.
- **Agentic technique:** to be chosen when the milestone starts.
- **Harness feature:** to be chosen when the milestone starts.

## 7. Dynamic rules (built; batch verification and window check pending)

Rules that change during a run instead of staying fixed: for example weights that vary with
time, with local density, or with per-particle state such as energy or age. The design is open
and starts with a research and architecture pass.

### Proposed first mechanism: predators (2026-12-15)

Asked for by the user on 2026-12-15: explore behavioural roles, starting with predators. This
is a proposal from a brainstorm, not a design; nothing is researched or built. The user wants
to talk roles and traits through during the design phase and to learn the subject, so the
design starts as a discussion with the user, with the options and their trade-offs explained,
and not as a finished document handed over.

- **What exists already:** pursuit without consequence. The asymmetric matrix lets one colour
  chase another that flees (`rules/chasers.toml`); nothing is ever caught.
- **Proposed: conversion on contact, with a fixed particle count.** A predator that touches
  prey changes the prey's colour; a per-particle energy counts down, and a starving predator
  turns back into prey or "grass". As data: a second matrix (who converts whom) and a few
  energy parameters in the rule file. Expected, not measured: populations that rise and fall
  in waves, and spiral waves for a rock-paper-scissors cycle.
- **Proposed companion: per-species traits.** Speed cap, friction and the radii are global
  today; letting them differ by colour makes roles differ (fast predators that sense far,
  slow agile prey, stationary plants). Independent of conversion.
- **Later, not in this milestone unless the design says so:** birth and death with a varying
  particle count. It touches everything that assumes a fixed count.
- **Other roles raised, for the design discussion:** plants or food, scavengers, parasites,
  symbionts, and flocking (alignment) for herds.
- **Constraints known now:**
  - Conversions are decided from the state at the start of the step and applied afterwards,
    so the result does not depend on visiting order and the grid and all-pairs searches stay
    bit-identical.
  - The new rule-file fields are optional; the nine library entries behave exactly as now.
  - Showing that predation works needs per-colour counts over time. The runner keeps no time
    series (the metric gap recorded under milestone 5).
  - Colours that change during a run: the renderer already reads the colour every frame; the
    cluster metrics and the library's boxes assume nothing about it, but check.

### Research pass (2026-12-16)

Started on 2026-12-16; the user chose milestone 7 ahead of 6b and the 7b spike. Three
researchers ran in parallel: prior work on predator-prey conversion, prior work on dynamic
rules in particle systems, and a map of our code. The harness log was not connected, so the
reports exist only in that session; what follows is the summary. The two web reports rest
mostly on abstracts and search snippets, not on full papers or source code. Nothing was run.

- **Read in sources:**
  - Cyclic three-species models (Reichenbach, Mobilia and Frey, 2007 and after) coexist in
    rotating spiral waves below a critical mobility and lose all but one species above it.
    Off-lattice versions exist, and there interaction range and mobility both control
    coexistence. The published particle runs used about 50,000 individuals; ours has 1,000.
  - Per-pair radii are in the original (Ventrella's Clusters) and in Tolvera. Sayama's Swarm
    Chemistry has per-species kinetic parameters and passes a "recipe" on collision, the
    closest prior art to traits plus conversion.
  - No project was found that combines a particle-life force matrix with colour conversion,
    and no source compares deterministic with probabilistic conversion.
- **Recalled by the researchers, not checked:** two states (predator, prey) at this size go
  extinct or freeze; sustained waves need a third state with a delay (grass that regrows, or
  the recovery step of SIRS). "A starving predator turns into grass, grass turns into prey
  after a delay" is that cycle.
- **Inferred, for the design:**
  - Make the conversion data general enough for both a food chain and a rock-paper-scissors
    cycle; try the pure cycle (no energy) as the baseline with the fewest parameters.
  - A matrix of yes/no cannot say what the prey becomes; the data needs a target colour.
  - Mobility in our model is distance moved per step against the contact radius. Expect a
    narrow window of speeds, and extinction on some seeds: a library box for such an entry
    should assert a survival fraction over seeds.
  - A speed cap per species may change nothing: force strength 100 and friction 2 give a
    terminal speed near 50, under the cap of 200. Force strength and friction set the speed.
  - Alignment fits as a pairwise term `k * w(d) * (v_j - v_i)` with no extra pass, but with
    no self-propulsion it is likely to lock clusters, not make travelling herds.
- **From the code map** (read in the code, with the lines in the report):
  - Per-species traits are the smaller change: no new state. The grid takes the largest
    `r_attract` and the step's own distance test stays exact. `MetricsConfig::for_params`
    derives the cluster link radius from the one global `r_repel` and needs a rule.
  - Conversion fits the step as it is: each particle already sees every neighbour's index and
    distance, so "prey `i` looks for a converter in contact" writes only its own slot and
    needs no second pass. Energy credited to the predator is a write to another particle and
    must go through a buffer. Initial energy must not draw from the RNG, or every spawn
    changes.
  - `edit::nudge` and `edit::randomised` in the app rebuild a rule set from the matrix and
    the parameters only, so they would silently drop any new field on every edit.
  - `rules/README.md` says any format change, even an optional key, bumps `format`. Optional
    tables with the version unchanged contradict it; decide which gives way.
  - Per-colour counts over time change the runner's JSON, which tests pin as text.
  - No test pinned absolute state: a change that moved the grid and all-pairs searches the
    same way would have passed everything. `crates/runner/tests/golden_state.rs` was added
    to close this before the step is touched.
- **Not settled:** deterministic against probabilistic conversion; the contact radius; how
  energy is gained and lost; whether predators need the attraction matrix to find prey;
  whether the runner keeps a time series for every run or only on request.

### First stage: conversion on contact (built 2026-12-16 and 2026-12-17)

Design: `docs/design/07-dynamic-rules.md`; where the code departs from it is in the design's
amendment "as built". On 2026-12-16 the user chose: conversion on contact with a fixed count,
as a general list of rules, the pure cycle first and energy later; a probability per
conversion; the population series first; per-species traits after. The six open questions of
the design's section 11 were shown to the user with their defaults and stand at those
defaults; the user has not answered them one by one.

Built, in the design's task order, each by one implementer, with a verifier and a reviewer
after tasks 1 and 2, after 3 and 4, after 5 and 6, and after 7 and 8. The harness log was not
connected, so the reports exist only in the session that ran them; this is the summary.

- **Runner (tasks 1 and 2).** `--population-every N` records per-colour counts, and each run
  reports `survived` and per-colour amplitude, cycles, period and phase; the summary a
  survival fraction. Without the flag the JSON is byte-identical to before (40 outputs
  compared against a build of the previous commit).
- **Core (tasks 3 and 4).** `Conversion`, `ConversionSet`, the `with_*` methods, and the step.
  Without conversions the state is bit-identical to the previous commit (1,000 configurations
  and all library entries compared) and the grid step is 1.4% to 2.6% slower (design budget
  3%). The verifier's second implementation of the step, written from the design text, agrees
  with the real one after every step across nine rule shapes.
- **Rule files (task 5).** `format = 2` with `[conversion]`; files without it are still
  written as format 1, byte for byte as before.
- **App (task 6).** Edits, `N`, library switches and saves keep the conversions; a read-only
  panel block; the chance seed follows the run's seed. Nobody has looked at the window.
- **Library (tasks 7 and 8).** Dynamic entries have their own box
  (`crates/runner/tests/dynamic_library.rs`). `rules/cycle.toml`: survival 20 of 20 on the
  tuning seeds (1-20) and 20 of 20 on the held-out seeds (101-120, run once); worst per-seed
  `min_amplitude` 0.351 and 0.360, worst `min_cycles` 20 and 20; the box is survival at least
  0.9, amplitude at least 0.25, cycles at least 15. Every static entry has amplitude exactly
  0 at the same settings. The figures and the designer's findings are in `rules/LIBRARY.md`.

What the first measurements showed, against what was expected:

- The oscillation does not need the forces: an all-zero matrix with the same conversion table
  gives nearly the same waves. At contact radius 60 each particle has about 8 neighbours in
  reach, so 1,000 particles behave close to a well-mixed reaction.
- The matrix decides whether the particles clump. With a positive self weight they freeze
  into still clusters (up to 47 at +0.3, speed about 0.05) and the amplitude falls to at most
  0.025. A zero self weight still cycles at the standard settings. No metric reads the colour
  of a cluster.
- A long reach with a low probability survives best; a contact radius under `r_repel`
  converts almost nothing. This is the opposite of the hint from the lattice literature
  (slow, local conversion with domains).
- 300 particles is too few: 5 of 20 seeds keep all three colours (876x493, the same density).

What the final verifier added on 2026-12-17 (fresh seeds, long runs, sensitivity):

- **Fresh seeds 1001-1064:** 64 of 64 survive and are inside the box; `min_amplitude` 0.329
  to 0.709, `min_cycles` 20 to 26.
- **A colour can die in a very long run.** At 100,000 steps on seeds 3001-3016, seed 3012 lost
  a colour at step 59,500 (about 16 minutes in the app) and the field is then one colour for
  good. None was lost at 300,000 steps on seeds 4001-4010. That is 1 loss in about 4.6 million
  seed-steps, so the survival limit over 6,000 steps is safe, but the entry is not eternal.
- **The box holds at the standard settings only.** At 2,000 particles and the same density
  the lowest `min_amplitude` is 0.253 against a limit of 0.25: the swing of the counts
  shrinks roughly with the square root of the particle count. In the same world at 2,000
  particles the period falls to about 65 steps. Raising the app's default count would change
  this entry.
- **The contact radius is the only sharp lever.** Radius 55 is on the `min_cycles` limit, 50
  is outside it on 31 of 32 seeds, and 45 loses colours. Probability and the three weights
  can move by 10% to 50% with every seed still inside the box.
- **`amplitude` is about double the typical swing** (median swing 0.231 of the particles
  against a median reported 0.473), so the limit of 0.25 asserts one large round per run.
- A one-off measurement outside the runner suggests one-colour patches: within 60 units a
  neighbour is the same colour 1.9 times as often as in a well-mixed field. Whether they
  travel as fronts is still for the window.
- Nothing measures where a colour is. Whether the change travels as fronts or happens
  everywhere at once is not known, and only the window can say today.

A last fix round on 2026-12-17 corrected the wording of `rules/cycle.toml` (comments and
description only; no value changed) and of its section in `rules/LIBRARY.md` to these
figures, and added eight fast tests of the dynamic suite's scaffolding. After it: `cargo test`
957 passed, 0 failed, 9 ignored; clippy, fmt and the wasm check pass; the full-size dynamic
suite passes with the same figures as before.

Pending for this stage:

- **Window (a person),** in the batch verification queue. Nobody has seen a converting run. `cargo run -p gameofme -- 7 --rules
  rules/cycle.toml`, or `]` to `cycle`. The list is in the design's section 8 and in
  `rules/LIBRARY.md`; the open question is fronts against a uniform flicker, and whether a
  round of about 3 seconds is a good pace. A watch of 15 minutes or more may end in a single
  colour; say whether that is acceptable for a library entry.

Left open, to record or fix later:

- **Metric gaps:** a spatial figure per colour (segregation or domain size); `amplitude` is
  the largest round in the window, not the typical one; `cycles` scatters by about 3 between
  colours of one seed and has the weaknesses listed in the design's section 6.
- The step count is part of the draw, so a simulation rebuilt from a mid-run state does not
  continue the same history; a future save or resume of state must carry the step count.
- The boxes of the dynamic entries live in test code, like the static ones; both must become
  data before milestone 9.
- A save after `N` on a converting rule set is named `random-N-NNN.toml`; its description
  says the conversions were kept but cannot name where they came from.
- `[params]` given as a bare array still loads positionally (older than this milestone).
- The golden fingerprints were recorded on one machine (macOS arm64) and may all differ on
  another, because of the platform's `exp`.

### Second stage: energy and starvation (built 2026-12-18 and 2026-12-19)

Design: section 12 of `docs/design/07-dynamic-rules.md`, with its amendment "stage 2 as built".
A colour may have `initial` energy, a `drain` per second and a colour it becomes at zero
(`starve_to`), and a conversion rule may give its converter a `gain`. The count stays fixed.
Rule files carry it as `format = 3`. The library entry is `rules/chain.toml` (predators, prey
and grass, a round of about 640 steps), 20 of 20 seeds surviving on the tuning and the held-out
seeds; its figures are in `rules/LIBRARY.md`.

The core, rule files and app were verified and reviewed. The verification of the runner, the
test scaffolding and `chain` stopped partway and is in the batch verification queue. Known gaps
are in the design's section 13.6.

The user closed the milestone to further development on 2026-12-19. Per-species traits moved to
the genomic-evolution release.

- **Done when:** at least one dynamic mechanism is expressible in a rule file, is still
  deterministic, and produces behaviour no static rule set in the library shows.
- **Agentic technique:** research before design. Several researchers survey prior work in
  parallel and the architect weighs their reports.
- **Harness feature:** to be chosen when the milestone starts.

## 7b. Web build

Required by the user on 2026-12-15: the app must be hostable in a web browser (Bevy compiled to
WebAssembly). Placed after milestone 7 by the user, so that core functionality comes first.
Kept as 7b so that the numbers of milestones 8 and 9, used throughout the documents, do not
move. Notes, findings checked against source and a task outline (W0 to W8) are in section 6 of
`docs/design/06-interactive-controls.md`.

- **Known so far:** the app passes `cargo check --target wasm32-unknown-unknown`, and that
  check is a gate on every milestone 6 task. It has never been linked or opened in a browser.
  Files, the command line and stderr do nothing there; milestone 6 puts them behind the `Host`
  trait. Native and browser results are not guaranteed bit-identical.
- **Worth doing early:** the spike (W0), building the unmodified app for the web and having a
  person open it. About half an hour, no code, and its result could change the plan.
- **Needs the user's approval when it starts:** web-only dependencies in the app (a change to
  the dependency rule), the build tool, and a GitHub Pages workflow.
- **Done when:** to be set when the milestone starts.

## 8. Adaptive rules (built; batch verification and window check pending)

Started on 2026-12-22. The user chose it ahead of 6b and 7b; the web build is skipped for now.
Built and reviewed on 2026-12-23. Design: `docs/design/08-adaptive-rules.md`; its section 12 has the
result, the tuning rounds and what differs from the design.

- **Result:** on held-out seeds 701-708, run once, one controller (`controllers/hold-half.toml`)
  took four poor starts into the band by step 1,445 at the latest and held it for at least 99.4%
  of the readings after step 4,000. The control, with both gains at 0, held 0%.

- **Target:** the share of particles in clusters, held between 0.40 and 0.60. Cluster count was
  the first idea, but it rises and then falls as clusters merge, so it cannot steer a controller.
- **Actuator:** one bias added to every weight, set by a PI controller inside the step, and
  described by an optional `[adaptation]` table (`format = 4`).

Close the loop inside a run: the simulation measures itself and adjusts its own rules toward a
target, such as holding cluster count in a range.

- **Done when:** a run started from a poor rule set reaches and holds a stated metric target. The
  numbers are in the design's section 8.
- **Agentic technique:** evaluator and optimiser. One agent proposes a controller, another
  scores it, and they repeat.
- **Harness feature:** a skill that holds the one scoring command, so the agent that tunes and
  the agent that scores use the same yardstick.

## 9. Evolution

A population of rule sets, mutated and recombined, scored by the headless runner and selected
over generations. Decide between a fixed fitness function and novelty search.

- **Done when:** an unattended run of many generations yields rule sets that score better than
  the hand-made library on the chosen measure, and the best ones are saved to it.
- **Agentic technique:** long-running unattended work, and the comparison between evolution
  driven by plain code and evolution with an agent in the loop proposing mutations.
- **Harness feature:** scripted workflows and scheduled runs.

Designed on 2026-12-24 in `docs/design/09-evolution.md`. The user approved it on 2026-12-25 with
every default of its section 1.

To do, in order:

- [x] User: the decisions in section 1 of the design. Group motion is the measure; success is
  beating at least 3 of `chasers`, `herds`, `drifters` and `boil` on held-out seeds; up to 3
  winners enter as `evolved-*`, which also changes two name lists in the app's tests; the
  agent-against-code comparison runs after the plain-code result. The user starts the night run
  by hand, so its script is not added to `.claude/settings.json`.
- [x] Tasks 1 and 2 (group metrics in the core and the runner): built and reviewed on
  2026-12-25; the review's five small findings are fixed.
- [x] Tasks 3 to 7 (measure, genome, archive, store, confirm and holdout, night script): built on
  2026-12-25. Tasks 3 to 6 are reviewed and the findings fixed; the script was read by the main
  session only.
  Trial (`evolution-runs/trial`, seed 2, 3 generations of 48, killed once and resumed): 8 of 16
  cells filled, 5 confirmed on seeds 5001-5016, 3 of them in target cells (`chasers`, `drifters`,
  `boil`). Do not run `holdout` on it: that would spend the held-out seeds. A generation took 124
  to 198 s, so a night of 150 takes about 5 to 8 hours, with the lid open and the charger connected.
- [ ] Tasks 8 and 9 (the night run, a look at the elites, the library entries). Ready to start;
  the user put the night run off on 2026-12-25. The user looked at the trial's five elites in the
  window on 2026-12-27 and saw different group behaviours, so the measure stands.
- [ ] Tasks 10 to 12 (agent arm, comparison, closing the records). Task 10
  (`step`, the skill `evolution-agent-arm`) was built on 2026-12-25, ahead of the night run, and
  reviewed and fixed on 2026-12-27. For task 11: the agent has `CLAUDE.md` in its context, which describes some library
  entries in words; state that beside the result.
- [ ] Add the lines of the design's section 10 to the batch queue as the tasks finish.

Handoff, 2026-12-27 (the harness log was not connected). Pick up here:

1. Task 10 is reviewed and its findings are fixed: `step` refuses a proposals directory without a
   `*.toml` file, its errors name no seed, and `compare` reports the places lost to unusable files.
   The fixes themselves were checked by the main session, not by a second review.
2. The trial's elites were looked at on 2026-12-27. The user starts the night run with
   `scripts/evolve-night.sh night1` (lid open, charger connected). It builds from the working tree,
   so do not start it with the tree half-changed.
3. Task 11 waits for the night run's result. Start its three agent sessions with the harness server
   and its hooks off, since the shared log would carry one run's ideas into the next, and leave the
   source unchanged until all nine runs are done. `holdout` only on the user's word.

Loose ends from before this milestone:

- [ ] The batch verification started on 2026-12-23 is unfinished and its queue is still full.
  `crates/sim/tests/verifier_m8_adaptation.rs` comes from it; checked on 2026-12-25, it is
  complete, passes and is committed.
- [ ] The harness log server failed to connect on 2026-12-24, so that session logged nothing
  there, including no handoff.

## 10. Second engine: Cellular Potts cells (prototype accepted; Bevy version being built)

Started on 2026-12-27 at the user's word, while milestone 9 waits for its night run. The
research pass was done the same day by four researchers in parallel; its result is
`docs/design/10-second-engine-research.md`. On 2026-12-27 the user chose
Cellular Potts with the Act extension and asked for a prototype. The design is
`docs/design/10-cellular-potts-prototype.md`; its tasks 1 to 6 are built and reviewed, with the defaults of its
section 9 (the user has not answered those questions). The results are in its section 10: every
criterion for the active cells passed on tuning and held-out seeds, and one held-out control run
missed one limit, so strictly the held-out test did not pass. The user watched the web page on
2026-12-27 and accepted the look ("great as a baseline, we'll build more on top of it"), so task 7 is
closed and Cellular Potts is the second engine. Next, at the user's word: the engine in Bevy,
designed in `docs/design/11-potts-in-bevy.md`. Its tasks 1 to 4 were built the same day: the prototype
moved to `crates/potts`, and `gameofme-potts` in `crates/app` opens the window. The user has yet to
look at it. Until milestone 9's runs are done, `crates/sim`, `crates/rules`, `crates/runner`, `rules/`
and the locked versions stay as they are; `gameofme-evolve` was byte-identical before and after.
Likely next: several kinds of cell with an adhesion matrix, then chasing or division.

Raised by the user on 2026-12-15 as something to explore eventually: amoeba-like bodies whose
shape is part of the physics, not only of the drawing, possibly with a different rules engine
entirely. Exploratory: its place after milestone
9 is a default, not a decision.

- **Candidate models,** from nearest to the present one to furthest. Written before the
  research, which corrects some of it:
  - Particle life with bonds: particles that come close form spring links, with a limit per
    species, so chains can close into membranes. Extends the present model.
  - Particle Lenia: particles move down the gradient of an energy computed from a smooth
    density field of their neighbours. Suggested as the first to try: still particles, still
    deterministic, the same neighbour search, and the field it computes is close to the one
    milestone 6b draws.
  - Spring-mass cells: each cell a ring of points with springs and an area-conserving
    pressure. Division and fusion would have to be programmed, not emergent.
  - Cellular Potts: a grid of sites, adhesion energies and a volume constraint. Stochastic,
    so it needs the seeded generator.
  - Reaction-diffusion: a field on a grid, no particles.
- **What it would take:** a second engine crate beside `crates/sim`, with both behind a
  shared interface for stepping, exposing state to draw and reporting metrics (the app and
  the runner hold a concrete `Simulation` today); a model field in the rule file; metrics
  per engine. The architecture rules stay: deterministic, rules as data, behaviour measured,
  no engine dependency in the core, the app hostable in a browser.
- **Must not break:** the present engine, its rule library and the metric boxes.
- **Done when:** to be set when the milestone starts. It starts with a research pass over
  the candidates.
- **Agentic technique:** to be chosen when the milestone starts.
- **Harness feature:** to be chosen when the milestone starts.

## V. Batch verification

Decided by the user on 2026-12-22: development and fast tests come first, and the slow checks
are run together in this milestone instead of after each task. The rules are in `CLAUDE.md`,
"Development first, verification in batches". It has a letter because it has no fixed place in
the order: the user starts it, and it can be run more than once.

- **What it runs:** the `verifier` agent over everything in the queue, both full-size library
  suites (once, on the final code), the many-seed and long runs the queue asks for, the
  benchmark if the step changed, and the window checks, which need a person.
- **Done when:** every queue line has passed or has a recorded failure that the user has
  accepted, and the milestones it covers are moved from `built` to `done`.

First run started by the user on 2026-12-23, on `ed42ac9`.

Queue (add a line when a task finishes; remove it when it has been checked):

- Milestone 5, window: the nine static library entries (`rules/LIBRARY.md`).
- Milestone 7, stage 2 (`b3987e7`): the unfinished verification of the runner, the scaffolding
  and `chain`: fresh seeds, long runs, sensitivity, seeded faults and the benchmark. The list,
  with the seeds already spent, is in `docs/design/07-dynamic-rules.md`, section 13.1. Its item
  on numeric claims is partly done: the typical peak sizes were reproduced on 2026-12-22.
- Milestone 8 (`5093453` and `4e43508`): the verifier over the whole
  change, and:
  - The score on at least 64 fresh seeds (1-8 and 701-708 are spent), and `frost` for 20,000 steps
    on many seeds: does the controller really stay in the band? In tuning, other gains failed on one
    or two seeds of eight, sometimes only after step 9,000. Then 200,000 steps on a few seeds.
  - Sensitivity to the gains, `every`, particle count and world size.
  - Recompute a score from ordinary reports and `--adaptation-trace`; compare the 6.2 command's
    bytes across `--jobs` values.
  - Against a build of `b4f5506`: runner JSON for every file in `rules/`, with and without
    `--population-every`; `to_toml` output for the library and random rule sets; the step benchmark
    without an adaptation.
  - Grid against all-pairs with an adaptation, on many seeds and long runs; repeated `set_rules`
    during an adapting run; malformed and random `[adaptation]` tables; random key sequences in the
    app.
  - `cycle` and `chain` with an adaptation: does a colour die out more often?
  - Step time in the app at `every = 5`, above all on dense rule sets such as `continents`.
- Milestone 8, window (how to open one is in the design's section 12.4): is the adaptation block
  readable and does the panel still fit with conversions and energy shown; does its live line, at up
  to 12 changes a second with `every = 5`, distract; does the picture jerk as the bias changes; does
  a nudge keep the bias?
- Particle look, window (`crates/app/src/render.rs`): dots are shaded discs with a halo. The user
  looked on 2026-12-25 and approved the look. Not reported: do six colours stay distinct in dense
  clusters, and does the frame rate hold at 1,000 particles?
- Milestone 9, tasks 1 to 7 (the evolution search), beyond the lines of its design's section 10:
  - Kill `start`, `resume` and `confirm` at random moments with a filled archive, at `--jobs` 1, 3
    and 8, and compare the files byte for byte. Kill `holdout` on test seeds only.
  - Exit code 3 on a real `--max-hours` stop; do debug and release builds share a fingerprint?
  - The night script: a reboot during a run, a full disk, closing a real Terminal window.
- Milestone 9, task 10 (the agent arm): `step` with a wrong `--proposals` directory on a full-size
  external run (nothing may be spent), and the `unusable` counts in the real nine-run `compare`.
- Milestone 10, the Cellular Potts prototype: runs of 100,000 steps, many more seeds, a full check for
  a bias of the grid's directions, the state hashes in the browser and natively over more steps and
  seeds and on a machine that is not ARM, and the step time in a real browser.
- Milestone 10, the Bevy window: long runs; 50 cells at 1,920 steps per second, which should slow
  down and not freeze; its CPU use against the particle app; the program in a real browser.
- Milestone 7, window: `cycle` and `chain`, and the panel's energy block and a save. The
  questions are in section 13.4 of the same document.

## Next release: genomic evolution (planned)

Decided by the user on 2026-12-19: the milestones above stay as they are, and evolution with a
genome per particle is the next release. Source brief: `docs/design/brainstorm/evolving-cells-design.md`
(cells with a neural brain, an energy ledger, splitting with mutation, no fitness function).
It is a different model from ours, so it is not adopted as written. Points from the
discussion, for the architect when it starts; nothing is designed:

- **Smallest step:** a per-particle genome that starts as a copy of its colour's matrix row,
  with colour kept as the visible tag. The rule file's matrix becomes the founder genomes;
  with mutation off, every library entry behaves as now.
- **Heredity without a varying count:** a conversion makes the converted particle a mutated
  copy of the converter's genome (as in Sayama's Swarm Chemistry). Splitting with a varying
  particle count, and the brief's neural brain, are later steps.
- **Per-species traits** (milestone 7's unbuilt stage 3) move here as per-particle trait
  genes, so they are designed once.
- **Prerequisites already recorded in milestone 7** (design section 13.6): bounds on large
  energy (left documented on 2026-12-19), a `with_parts` constructor, library boxes as data,
  resuming from a mid-run state.
- **Changes the brief needs for this project:** an exact (integer) energy ledger if
  conservation is asserted; no threads in the core (wasm, no dependencies); mutation drawn
  from the stateless chance hash; a population snapshot format, since a rule file no longer
  captures a run.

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
- **Rendering defaults.** Dots at an edge are not repeated on the opposite side. The pause
  key that used to be listed here was decided in milestone 6: `Space` pauses and `.` takes
  one step while paused (built 2026-12-15, not yet tried at the window).

Closed: **matrix orientation.** The architect read the reference project's force loop in
milestone 4; its rows are the moved particle, the same as our `weight(subject, other)`.
