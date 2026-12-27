# gameofme

A particle-life sandbox in Rust, and a practice ground for agentic software development.
The project has three goals, and work should serve at least one of them:

1. **Particle automata.** Build a particle-life simulation modelled on
   [abiogenesis](https://github.com/DylanRJohnston/abiogenesis), grow a library of behavioural
   rule sets, then make rules dynamic and adaptive, and eventually evolved.
2. **Agentic automation.** Learn to split work across agents with distinct roles.
3. **Agentic harnesses.** Learn how the scaffolding around agents (instructions, hooks, skills,
   shared logs, verification loops) shapes what they can build.

Goals 2 and 3 mean the user is here to learn, not only to ship. When you use an agentic
technique (a subagent, a hook, a workflow, a claim), say in one or two sentences what it is and
why it fits, so the session doubles as a lesson.

## Current state

Milestones 1 to 4 are done: the simulation core is tested, the app draws it, neighbour search
uses a spatial grid, and rule files load in the app and in a headless runner that reports
metrics. Milestone 5 (the rule library) is built, verified and reviewed, with the window check
pending: nine static entries in `rules/`, indexed with their figures in `rules/LIBRARY.md`,
each with a box of metric ranges in `crates/runner/tests/rule_library.rs`. A person has not
yet looked at any of the nine entries. Milestone 6 (interactive controls) is done, built,
verified and reviewed on 2026-12-15: the app has a text panel showing the matrix and
parameters, keys to edit them live, randomise, switch library entries, save, pause and
single-step. A person looked at the window on 2026-12-15 and confirmed that the controls
work; the 16 items of the checklist (section 3.2 of
`docs/design/06-interactive-controls.md`) were not reported one by one. That is the latest
look at the window, and it does not cover the nine library entries of milestone 5.
Before it, a person looked on 2026-12-12 and confirmed that the app draws a rule
file (three colours for `rules/sample.toml`, kept across `R`, and `still.toml` coming to
rest); the full controls checklist of milestone 2 was last run on 2026-12-10. Agents cannot
see the window, so any change to what is drawn needs a person to look again. Update this
section as milestones land.

Milestone 7 (dynamic rules) is built in two stages and closed to development (the user's
decision, 2026-12-19), with part of its verification and the window check waiting in the batch
verification queue of `BACKLOG.md`. Stage 1, built on 2026-12-16 and 2026-12-17: conversion on contact with a fixed particle count. A rule set may carry
conversion rules ("a particle of colour `by` within a contact radius of one of colour `from`
turns it into `to` with a probability per step and pair"), rule files carry them as
`format = 2`, the runner reports per-colour population series and figures on request, and the
library has its first dynamic entry, `rules/cycle.toml` (three colours in a ring, populations
rising and falling about every 200 steps), with a box in
`crates/runner/tests/dynamic_library.rs`. The box holds at the standard settings only (the
swing shrinks as the particle count grows), and in a very long run a colour can die out for
good (one seen at about 60,000 steps). The design is `docs/design/07-dynamic-rules.md`.
Stage 2, built on 2026-12-18 and 2026-12-19: energy and starvation (design section 12). A colour
may have an `initial` energy, a `drain` per second and a colour it becomes at zero
(`starve_to`), and a conversion may give its converter a `gain`; rule files carry this as
`format = 3`. Its entry is `rules/chain.toml` (predators, prey and grass, a round of about 640
steps). The library now has eleven entries, nine static and two dynamic, beside `sample.toml`.
Nobody has looked at a converting run in the window. Per-species traits were not built; they
moved to the genomic-evolution release (`BACKLOG.md`, "Next release").

Milestone 8 (adaptive rules) is built and reviewed (2026-12-23), with batch verification and the
window check in the queue of `BACKLOG.md`. A rule set may carry an adaptation: every few steps the
simulation measures its share of clustered particles and adds one bias to every weight, set by a
PI controller, to hold that share in a band. Rule files carry it as `format = 4`. The tuned
controller is `controllers/hold-half.toml`; it passed on held-out seeds 701-708. No library entry
uses it. The design, the result and the tuning rounds are in `docs/design/08-adaptive-rules.md`.

- `crates/sim` (`gameofme-sim`): the simulation core, with no dependencies. `Simulation` owns a
  `World`, a `RuleSet`, `Particles` and a fixed `dt`, and advances with `step()`. Neighbour
  search sits behind the `NeighbourSearch` trait: `SpatialGrid` (a wrapped grid, the default)
  and `AllPairs` (the slow oracle, reached with `Simulation::with_search`). The two give
  bit-identical state, and tests compare them. It has its own `Vec2` and its own
  seeded `Rng`; do not add `glam` or `rand` to it. `metrics` measures a state (mean speed,
  kinetic energy, cluster figures from connected components). `Simulation::from_seed` is the
  one way to build from a seed; the runner and the app both use it. `SimError` names the bad
  field and value. A `RuleSet` may hold a `ConversionSet` (`conversions()`); `with_matrix`,
  `with_params` and `with_conversions` give a revalidated copy with one part replaced and
  every other part kept, and are the way to edit a rule set (`RuleSet::new` gives one with no
  conversions). It may also hold an `EnergySet` (`energy()`, `with_energy`): add energy before
  giving a conversion a gain, and zero the gains before removing it. After the move the step
  credits gains, drains and starves, then converts; energy never affects which conversions
  happen. It may also hold an `Adaptation` (`adaptation()`, `with_adaptation`). `Simulation::rules()`
  always returns the authored rules; the biased weights are derived state, read with
  `matrix_in_force()`, and `Simulation::adaptation()` gives the last reading and the bias. Never
  feed `adapted(bias)` back as authored rules. `set_rules` keeps the bias when old and new rules
  both adapt. `Simulation::starved` and `converted` count events. The step decides conversions from the colours at the start of the step and
  applies them after the move; the random draw is a stateless hash of the simulation's chance
  seed, the step count and the two particle indices (`rng::chance`), so it uses no `Rng`
  stream. `from_seed` sets the chance seed to the seed. A rule set without conversions takes
  the same arithmetic as before, which `crates/runner/tests/golden_state.rs` pins as
  fingerprints of the final state (recorded on one machine; see its header).
- `crates/rules` (`gameofme-rules`): rule files in TOML: `parse`, `load`, `to_toml`. Uses
  `serde` and `toml`. It checks shape and version only; values are validated by the core. The
  format reference is `rules/README.md`, and `rules/` is the rule library directory.
  `load_dir` lists and loads a directory's rule files, `render_numbered` gives the file name
  and text of a numbered save without touching a file, and `save_numbered` writes the first
  free `<base>-NNN.toml` and never overwrites. A build reads `format` 1 to 4; the
  `[conversion]` table needs format 2, `[energy]` and `gain` need format 3, `[adaptation]` needs format 4, and the writer emits the lowest version that can
  express the value (`format_of`), so a rule set without conversions is still written as
  format 1. A save larger than the 4 MiB load limit is refused.
- `crates/runner` (`gameofme-runner`, binary `gameofme-run`): steps a rule file over several
  seeds and prints metrics as one JSON document, byte-identical for the same build and
  arguments. `run()` is a library function so later code can score rule sets in-process. Uses
  `serde` and `serde_json`. Third-party dependencies are allowed in these two crates only
  (besides the app's Bevy, and `png` for the example program of `crates/potts`).
  With `--population-every N` each run also carries per-colour counts over time and figures
  from them (`survived`, and per colour amplitude, cycles, period and phase; module
  `population`), and the summary a survival fraction; a rule set with
  energy adds an `energy` object (starved, converted, mean per colour). Without the flag the
  JSON is unchanged.
  The figures' known weaknesses are listed in section 6 of the milestone 7 design.
  A rule set with an adaptation adds an `adaptation` object per run (when the band was reached, how
  long it was held, the bias; readings with `--adaptation-trace`). `--score-starts A,B,...` scores
  the controller of the positional file over those starts, each with a zero-gain control, and
  prints a different JSON document (module `adaptation`, `score`).
- `crates/app` (`gameofme`): the Bevy 0.20 front end. It owns a `Simulation` in the `SimState`
  resource, steps it in `FixedUpdate` at 60 Hz (at most 2 steps per frame), and redraws one
  mesh from the core's arrays each frame. Modules: `simulation`, `render`, `camera`, `hud`,
  `host`, `edit` (pure, no Bevy: step sizes and limits of an edit), `controls` (keys to
  `Action`s, applied by `apply_action`) and `panel` (the read-only text panel, built by the pure
  `panel_model`). Everything that differs between a desktop and a browser (arguments, what
  `--rules` names, the library, saving) is behind the `Host` trait in `host.rs`; `NativeHost`
  is the only shipped implementation, and tests use a file-less `MemoryHost`.
  It contains no simulation logic, and makes three kinds of write to the core: `step()`;
  replacing the whole simulation (`SimState::restart` and `SimState::replace_rules`); and
  `Simulation::set_rules`, only inside `SimState::tweak_rules`. The rule set in force is always
  `sim.rules()`; an edit builds a whole candidate with `RuleSet::with_matrix` or
  `with_params` (never `RuleSet::new`, which would drop the conversions) and swaps it in. A
  nudge keeps the particles; a library switch or randomise rebuilds from the current seed at
  step 0. Every simulation the app builds carries the run's seed as its chance seed, so
  `Shift+R` replays a converting run exactly. Conversions and energy are kept across nudges, `N`,
  library switches and saves, are shown read-only in the panel, and cannot be edited with
  keys. So is an adaptation, with its last reading and bias; the matrix shown and saved is the
  authored one; `r_attract` cannot be nudged below the contact radius.
  `--rules PATH` loads a rule file; without it the app draws random rules per seed, as before,
  until the first edit, switch or randomise pins the rules. The library is `rules/`, read once
  at start-up relative to the working directory. The app's tests have `gameofme-runner` as a
  dev-dependency. Default setup is 1,000 particles, 6 colours, a 1600x900 world.
  Measured grid step in that world: 1.1 ms at 1,000 particles, 4.7 ms at 2,000 and 35 ms at
  5,000 (a 60 Hz step has 16.7 ms), so the count could rise to about 2,000 to 3,000; raising
  it changes the picture and needs a person at the window.
- `crates/potts` (`gameofme-potts`): the second engine (milestone 10), a deterministic Cellular Potts
  model of crawling cells with the Act extension, accepted by the user on 2026-12-27. The library has
  no dependencies and its own `Rng`, `exp` and logarithm table, so native and WebAssembly states are
  identical; `web/hashes.txt` pins them. `PottsParams` holds the parameters, several kinds of cell
  and the adhesion matrix as plain data; there is no file format yet. `render` is the only definition
  of the look. `examples/potts.rs` has `measure` (gates fixed in the design) and `sheet` (a PNG of
  frames). Behind the feature `web-page` it also builds a plain web page; its `README.md` has the
  commands. The held-out seeds 101-116 are spent. Designs: `docs/design/10-cellular-potts-prototype.md`
  and `11-potts-in-bevy.md`.
- `crates/app/src/bin/gameofme-potts/`: the Bevy window for those cells, a second program in the
  `gameofme` package. It shares only the camera with the particle app, through the small library
  `crates/app/src/lib.rs` (`gameofme_app`), and contains no simulation logic. The two engines have
  no common trait yet.
- `.claude/agents/`: the project's agent definitions, listed under "Working with agents".
- `.claude/skills/run-app/`: a skill describing how to launch the app, for people and agents.
- `.claude/skills/score-controller/`: a skill with the one fixed command that scores a controller,
  so the agent that tunes and the agent that scores use the same yardstick.
- `controllers/`: rule files of which only the `[adaptation]` table matters, for `--score-starts`.
- `docs/design/`: one design per milestone, written by the architect. The implementer builds
  from it and the verifier checks against it.

`BACKLOG.md` lists the milestones in order with their status. Check it to see what is next, and
update the status there when a milestone starts or finishes.

The branch is `main`, tracking `origin/main` at `https://github.com/mpodkolzin/gameofme` (a
public repository). The remote's `legacy-cpp` branch holds an older, unrelated C++ project.

## Simulation model

The reference model, from abiogenesis (dual MIT/Apache-2.0, Bevy 0.16, nightly Rust):

- Particles have a position, a velocity and a colour (species). There are 6 colours by default.
- An interaction matrix holds one weight in [-1, 1] per ordered colour pair. `weight(subject,
  other)` is the force on a particle of colour `subject` from a neighbour of colour `other`;
  positive attracts. The matrix is asymmetric, which is what produces chasing and other
  lifelike motion.
- Force between two particles is piecewise linear in distance `d`:
  - `d <= r_repel`: repulsion from -1 up to 0, independent of the weight
  - `r_repel < d <= r_peak`: rises from 0 to the weight
  - `r_peak < d <= r_attract`: falls from the weight back to 0
  - beyond `r_attract`: no interaction
- Reference defaults: `r_attract` 75, `r_peak` 50, `r_repel` 25, force strength 100, friction 2.0,
  speed capped at 200.
- Each step: `v += F * dt`, then `v *= exp(-friction * dt)`, clamp speed, move, wrap toroidally.
- Neighbour lookup uses a spatial hash grid rebuilt every step, with wrapped cell coordinates.

Read the reference for ideas and write our own code. Do not copy its source, assets or presets.

## Architecture rules

These exist so agents can check their own work without a human watching a window.

- **The app must be hostable in a web browser** (Bevy compiled to WebAssembly, target
  `wasm32-unknown-unknown`). Required by the user on 2026-12-15. Nothing in `crates/app` may
  assume a file system, a command line, threads or a terminal without a web alternative, and
  `cargo check -p gameofme --target wasm32-unknown-unknown` must keep passing. The runner stays
  a native tool. The web build itself (page, tooling, hosting) is deferred to a later
  milestone; no web build has been run in a browser yet.
- **Keep the simulation core separate from rendering.** `crates/sim` is a plain library with no
  engine, window or GPU dependency. `crates/app` is a thin Bevy layer over it for rendering and UI.
- **The core is deterministic.** Given the same seed, rule set and step count it produces the
  same state. Use a seeded RNG passed in explicitly and a fixed timestep; never read wall-clock
  time or a global RNG inside the core.
- **Rules are data, not code.** A rule set (matrix plus parameters) is a serialisable value that
  loads from a file. The rule library is a directory of such files. Adaptive and evolved rules
  are built by transforming these values.
- **Behaviour is measured, not eyeballed.** Provide a headless runner that steps a rule set and
  reports numeric metrics (for example cluster count, mean speed, kinetic energy). Those metrics
  are how tests assert on behaviour and how evolution will score fitness later.
- Use stable Rust. The reference needs nightly; we avoid that.

Bevy changes its API between releases. Check signatures against the version in `Cargo.lock`
(docs.rs or the source under `~/.cargo/registry`) instead of relying on memory.

## Commands

```bash
cargo run -p gameofme                       # open the app window, seed 1
cargo run -p gameofme -- 42                 # a specific seed
cargo run -p gameofme -- 42 --rules rules/sample.toml   # the app with a rule file
cargo run -p gameofme -- --help             # usage and the key list; opens no window
cargo run -p gameofme --bin gameofme-potts  # the window of the second engine, the Cellular Potts cells
cargo run -p gameofme --bin gameofme-potts -- 42 --cells 50 --no-act   # a seed, 50 cells, the Act term off; --help lists the keys
cargo run -q --release -p gameofme-potts --example potts -- measure --cells 1 --seeds 1-8   # the cells' figures against their gates; --act 0 is the control
cargo clippy -p gameofme-potts --lib --features web-page --target wasm32-unknown-unknown -- -D warnings   # a gate on every change to crates/potts: nothing else compiles its web exports
cargo run -q --release -p gameofme-runner -- rules/sample.toml   # metrics as JSON, 5 seeds, about 2.5 s
cargo run -q --release -p gameofme-runner -- rules/sample.toml --seeds 1-3 --steps 500 --burn-in 300 --particles 300 --world 876x493   # quick: same density, about 15 times less work
cargo run -q --release -p gameofme-runner -- rules/sample.toml --steps 0   # the spawn alone: the no-structure baseline
cargo run -q --release -p gameofme-runner -- rules/cycle.toml --seeds 1-20 --steps 6000 --burn-in 1000 --population-every 10   # a dynamic entry: per-colour counts over time and their figures
cargo test                                  # whole workspace
cargo test -p gameofme-sim                  # core only; fast, does not build Bevy
cargo test --release -p gameofme-runner --test rule_library -- --ignored --nocapture   # the full-size library suite, ignored by default; about 5 minutes on 8 cores; batch verification only
cargo test --release -p gameofme-runner --test dynamic_library -- --ignored --nocapture   # the full-size suite of the dynamic entries (tuning and held-out seeds) and the zero-amplitude control of the static ones; batch verification only
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo check -p gameofme --target wasm32-unknown-unknown   # a gate on every change to the app; proves it compiles for the browser, not that it runs there
cargo bench -p gameofme-sim --bench step    # step time, grid against all-pairs; about 35 s; batch verification only, unless the task is about speed
scripts/evolve-night.sh NAME [--seed N]     # an unattended evolution search (150 generations of 48, 8 jobs), then confirm; detached, 6 to 8 hours; the same call resumes it; --help lists the options. The user starts it
cargo run -q --release -p gameofme-runner --bin gameofme-evolve -- --help   # start, resume, show, confirm, holdout, compare; runs live in evolution-runs/ (git-ignored)
evolution-runs/NAME/gameofme-evolve show evolution-runs/NAME   # a run's archive as JSON; a run started by the script is read and judged with its own copy of the program
```

`gameofme-evolve holdout` is run once ever, for one run, and only on the user's word: it spends the
held-out seeds 6001-6016. No script or agent starts it on its own.

The keys in the app, as `--help` prints them:

```
arrows        move the cursor over the matrix or the parameters
Tab           switch the cursor between the matrix and the parameters
= / -         raise / lower the selected value
Shift+= / -   the same in fine steps
N             new random weights, restart at this seed
] / [         next / previous library rule set, restart at this seed
S             save the rule set to saved-rules/
Space         pause or resume
.             one step, while paused
R             restart with the next seed
Shift+R       restart with the same seed
H             hide or show the panel
F             reset the view
left-drag     pan
scroll        zoom
```

The window title shows the seed, particle count, fps and steps per second. Run the app from the
repository root: the library (`rules/`) and the saves are relative to the working directory.
`S` writes `saved-rules/<base>-NNN.toml` (git-ignored, never overwritten); a saved file is an
ordinary rule file and can be given to the runner or to `--rules`.

The first build compiles Bevy and takes several minutes; later builds are incremental.
Before reporting work as done, run the fast checks (see "Development first, verification in
batches") and state the actual result.

The runner's cost grows with the square of the particle count in a fixed world: 100,000
particles take about 12.5 s per step. Keep to a few thousand, and shrink the world with the
count to hold the density. `gameofme-run --help` lists the flags.

## Working with agents

The shared harness log (`harness_*` MCP tools) is in use on this repository; the user's global
instructions describe when to log, claim and hand off. Use one task id per piece of work, named
like a branch (`sim-core`, `rule-library`).

The main session is the orchestrator: it breaks a goal into tasks, delegates them to the agents
below, and integrates the results. It should not write large changes itself.

| Agent | Does | Limits |
|---|---|---|
| `researcher` | Answers a factual question from code, docs, the web or the reference | Cannot edit files |
| `architect` | Designs a change and lists the implementation tasks | Cannot edit files |
| `implementer` | Writes code and tests for one scoped task | Stays inside the task |
| `verifier` | Runs tests and the headless runner, tries to break the change | Adds tests only; does not fix |
| `reviewer` | Reads the diff cold for bugs and broken project rules | Cannot edit files |
| `rule-designer` | Authors and tunes rule sets against the metrics | Rule files only |

"Cannot edit files" is enforced by the agent's tool list. The other limits are instructions in
its prompt, so check that they were followed. No agent may spawn further agents.

The usual order for a feature is researcher (if a fact is missing), architect, implementer,
reviewer. The verifier runs later, once for several features (next section). Keep author
and checker separate: give the verifier and reviewer the task and the diff, not the
implementer's explanation. Give every delegated agent the goal, the files to read, the scope
and what "done" means, since the brief is all it knows.

### Development first, verification in batches

Decided by the user on 2026-12-22, because verification runs took too long.

- **During development, run the fast checks only:** the tests of the crate being changed while
  working, then `cargo test`, clippy and `cargo fmt --check` once before reporting, plus the
  wasm check for a change to the app. New behaviour still comes with its tests. Short runner
  calls to see or tune a behaviour are fine.
- **Leave for the batch:** the `verifier` agent, the two full-size library suites
  (`--ignored`), sweeps over many seeds or very long runs, comparisons against a build of an
  older commit, and benchmarks. Do not start these during development unless the user asks. If
  a change looks risky without one, say so and let the user decide.
- **Queue what was left out.** When a task finishes, add a line to the queue under "Batch
  verification" in `BACKLOG.md`: what changed, the commit if there is one, and what to check.
- **Report it honestly.** Such work is "built, verification pending", not "verified" or `done`.
  Development of later milestones goes on meanwhile.
- **The batch is a milestone of its own,** started when the user says so. It works through the
  whole queue at once; failures go to an implementer, and only the failed checks are rerun.

When a new agent, hook, skill or workflow is added to the project, record it here in one line.

- Agent `orchestrator` (`.claude/agents/orchestrator.md`): a main session that cannot edit
  files, started with `claude --agent orchestrator`, for milestone 6. Its Bash can still write,
  so that half of the limit is an instruction, not enforced.
- Hook `.claude/hooks/fmt-on-edit.sh` (PostToolUse on Edit and Write): runs `cargo fmt --all`
  after any `.rs` file is edited. Never blocks.
- Hook `.claude/hooks/clippy-on-stop.sh` (Stop and SubagentStop): when a `.rs` file has
  uncommitted changes, runs clippy with `-D warnings` and sends failures back to the agent
  once. It also fires for read-only agents, which can only report what it says.
- Script `scripts/evolve-night.sh`: starts or resumes an evolution run detached from the terminal,
  under `caffeinate -i` (the lid must stay open), with its own copy of the program, then runs
  `confirm`. It never runs `holdout`.
- Skill `.claude/skills/evolution-agent-arm/`: the rules and the loop for an agent that plays the
  agent arm of the evolution comparison with `gameofme-evolve show` and `step`; a fresh session per
  run.
- Permissions in `.claude/settings.json`: an allow-list for `cargo test`, `clippy`, `fmt`,
  `check`, `build`, the core benchmark and the headless runner
  (`cargo run -q --release -p gameofme-runner`), so agents run them without a prompt.
  Only the user changes this list; an agent that wants an entry asks.
