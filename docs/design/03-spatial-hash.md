# Milestone 3 design: spatial hash (`crates/sim`)

Written by the architect on 2026-12-10, after reading `CLAUDE.md`, `BACKLOG.md`,
`docs/design/01-sim-core.md`, `docs/design/02-rendering.md` (section 2.3), all of
`crates/sim/src`, both files in `crates/sim/tests`, and `crates/app/src/simulation.rs`.

The architect also built a throwaway prototype outside the repository, against the core's
public API only. It was bit-identical to `AllPairs` over 714 configurations of 120 steps each,
and it supplied the timings quoted below. It is not a reference implementation; the
implementer writes from this document.

**Summary.** A new `SpatialGrid` files particle indices into cells with a counting sort and
hands out candidates by merging up to nine per-cell lists that are each already ascending. Any
input the grid cannot use degrades to a literal all-pairs loop. `Simulation::new` switches to
the grid; `AllPairs` stays as the oracle through `with_search`. The app needs no source change
and draws exactly the same states. A dependency-free bench target prints both searches side by
side.

Paths are relative to the repository root.

## 1. The design

### 1.1 What the existing code fixes for us

- The step calls `prepare(&world, &positions, params.r_attract)` every step
  (`crates/sim/src/sim.rs:76-77`). A radius changed through `set_rules` (`sim.rs:161-165`)
  therefore already reaches `prepare`; this milestone adds the missing test, not a mechanism.
- The step skips `j == i` and applies the exact distance test itself (`sim.rs:97`,
  `sim.rs:105`). A search only has to offer a superset of the true neighbours.
- The step asserts strictly ascending `j` in debug builds (`sim.rs:92-95`). `cargo test` runs
  with debug assertions on, so every differential test also checks the order.
- Positions inside a `Simulation` are always in `[0, w) x [0, h)` (`sim.rs:52-54`,
  `sim.rs:137`, `crates/sim/src/world.rs:50-55`).
- `Params::validate` rejects NaN, infinite, negative and subnormal radii
  (`crates/sim/src/rules.rs:42-60`). Through a `Simulation`, only 0 and normal values up to
  `f32::MAX` reach `prepare`. The trait is public, though, so `prepare` must survive anything.

The grid shape cannot affect the simulation state. Any layout whose cells are at least one
radius wide offers a superset of the neighbours, in the same order, and the step does the
rest. So the layout rules below are about speed and memory only, and they need no determinism
argument.

### 1.2 Types and module layout

| File | Change |
|---|---|
| `crates/sim/src/grid.rs` | new: `SpatialGrid`, private `Layout`, private `fn layout` |
| `crates/sim/src/lib.rs` | `mod grid;` and `pub use grid::SpatialGrid;` (after `lib.rs:48`) |
| `crates/sim/src/sim.rs` | default type parameter and `new` switch to `SpatialGrid` (`sim.rs:3`, `:8-11`, `:22-33`) |
| `crates/sim/src/neighbours.rs` | one sentence added to the trait contract; `AllPairs` unchanged |
| `crates/sim/tests/grid_differential.rs` | new: differential and contract tests |
| `crates/sim/tests/determinism.rs` | two oracle tests name `AllPairs` explicitly; `set_rules` tests added |
| `crates/sim/benches/step.rs`, `crates/sim/Cargo.toml` | new bench target, `harness = false`, no dependency |
| `crates/app/src/simulation.rs` | one new test; no non-test change |

```rust
// crates/sim/src/grid.rs
#[derive(Debug, Clone, Default)]
pub struct SpatialGrid {
    layout: Layout,       // Direct until the first prepare
    len: usize,           // positions.len() at the last prepare
    inv_x: f64,           // cells per world unit: nx / width
    inv_y: f64,
    cell_of: Vec<u32>,    // cell index of each particle, cy * nx + cx
    starts: Vec<u32>,     // offsets into `entries`, one range per cell
    entries: Vec<u32>,    // particle indices grouped by cell, ascending within a cell
}

impl SpatialGrid {
    pub fn new() -> SpatialGrid;            // same as Default
    /// Cells per axis after the last prepare; (1, 1) when it is acting as all-pairs.
    pub fn cells(&self) -> (usize, usize);
}

impl NeighbourSearch for SpatialGrid { /* prepare, for_each_candidate */ }

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Layout { #[default] Direct, Cells { nx: usize, ny: usize } }   // private

/// Pure; decides the layout from sizes only. Private, unit-tested directly.
fn layout(width: f32, height: f32, len: usize, radius: f32) -> Layout;

const CELL_MARGIN: f64 = 1.001;
const MAX_CELLS_PER_AXIS: usize = 4096;
const MAX_CELLS: usize = 1 << 20;
```

No `unsafe` anywhere. The name is `SpatialGrid`, not "hash": the world is bounded, so a cell
index addresses an array directly and nothing is hashed.

### 1.3 Layout: cell size, cell count, caps and fallback

All layout arithmetic is in `f64`. World sizes may be subnormal `f32` values or as large as
`f32::MAX / 4` (`world.rs:15-22`); every ratio and product of those is an ordinary `f64`.

```text
layout(width, height, len, radius):
  if len < 2 or len > u32::MAX          -> Direct
  if radius is NaN or radius < 0        -> Direct   // amendment, see below
  budget = min(len, MAX_CELLS)
  side   = max(radius * CELL_MARGIN, sqrt(width * height / budget))
  axis(size): want = size / side
              if !(want >= 3.0) -> 1          // also catches NaN
              else              -> floor(min(want, MAX_CELLS_PER_AXIS))
  nx = axis(width); ny = axis(height)
  if nx * ny == 1                       -> Direct
  else                                  -> Cells { nx, ny }
```

The real cell size on an axis is `size / n`, which is at least `side`, so at least
`radius * 1.001`.

**Amendment (implementation, task 1).** The original pseudo-code had no NaN or negative
guard, so `max` would have produced an ordinary grid for those radii, contradicting the
Fallback bullet below and the tests in 3.1. The explicit guard was added to match the prose.
Either behaviour satisfies the trait contract, since no pair is within such a radius.

A consequence of the one-cell-per-particle budget worth knowing when writing tests: very small
particle counts get `Direct` even in a roomy world (3 particles in 500 x 400 with radius 75
want cells about 258 wide, so no axis reaches 3 cells).

- **Margin of 0.1%.** The real argument is a rounding bound. The step's `delta` is an `f32`
  subtraction (`world.rs:58-66`), which can report a separation up to about `width * 2^-24`
  shorter than the true one. In cell units that is `n * 2^-24`, at most `2^-12` (0.024%) with
  4096 cells per axis. A 0.1% margin covers that four times over. Doing the cell index in
  `f64` makes its own error negligible (`n * 2^-52`).
- **What the margin costs.** Nothing, except when the world is an exact multiple of the
  radius. The app's default is such a case: 900 / 75 is exactly 12, so the grid uses 11 rows
  of 81.8 instead of 12 rows of 75. That is 9% more candidates on that axis.
- **Fewer than 3 cells on an axis collapses to 1.** With 2 cells, "left neighbour" and "right
  neighbour" are the same cell and would be visited twice. With 1 cell there is only that
  cell. So the neighbour columns are either `{cx}` or three distinct cells
  `{cx-1, cx, cx+1}` wrapped, and the same for rows. No de-duplication is ever needed. This
  answers the first carried-over bullet: `r_attract` above a third of the world gives 1 cell
  on that axis.
- **Budget of one cell per particle.** `side >= sqrt(area / len)` keeps the cell count at or
  below the particle count. This is the "tiny radius in a huge world" case: 400 particles in a
  `1e30` world get 20 x 20 cells, not `1e56`. More cells than particles would only add empty
  cells to walk every step.
- **Hard bounds.** At most 4096 cells per axis and at most `2^20` cells in total (4 MB of
  offsets). The total can exceed `len` only when one axis is narrower than a cell, and then it
  is at most 4096.
- **Fallback.** `Direct` is the degraded mode the backlog asks for. It stores only `len` and
  loops `0..len` skipping `i`, exactly like `AllPairs` (`neighbours.rs:40-46`). It is chosen
  for a radius of `f32::MAX`, infinity, NaN or negative, for a radius above a third of both
  axes, for fewer than 2 particles, and for more than `u32::MAX` particles. `prepare` never
  fails and never panics.
- **Radius 0** gives `side = sqrt(area / len)`, an ordinary grid. Nothing interacts because
  the step rejects every pair.

Layouts the prototype produced, for the tests to pin:

| World | Radius | Particles | Layout |
|---|---|---|---|
| 1600 x 900 | 75 | 400 | 21 x 11 |
| 500 x 400 | 75 | 400 | 6 x 5 |
| 226 x 226 | 75 | 400 | 3 x 3 |
| 225 x 225 | 75 | 400 | 1 x 1 (exact fit, margin tips it under 3) |
| 200 x 200 | 75 | 400 | 1 x 1 |
| 2000 x 100 | 75 | 400 | 26 x 1 |
| 100 x 2000 | 75 | 400 | 1 x 26 |
| 1000 x 1000 | 3 | 400 | 20 x 20 (budget-limited) |
| 1e30 x 1e30 | 75 | 400 | 20 x 20 (budget-limited) |
| 500 x 400 | 0 | 400 | 22 x 17 |
| 500 x 400 | `f32::MAX` | 400 | 1 x 1 |
| 307200 x 300 | 75 | 400 | 640 x 1 |

### 1.4 `prepare`: counting sort, no allocation in steady state

1. Store `len`. Compute the layout. If `Direct`, return.
2. Set `inv_x = nx / width`, `inv_y = ny / height` in `f64`.
3. For each particle in ascending index: `cx = min((x as f64 * inv_x) as usize, nx - 1)`, the
   same for `cy`, then `cell_of[i] = cy * nx + cx`, and count the cell.
4. Prefix-sum the counts into `starts`.
5. For each particle in ascending index, write `i` into its cell's next free slot in
   `entries`.

Step 5 walks particles in index order, so each cell's list is ascending without any sort. That
is the property the traversal relies on.

One way to do steps 3 to 5 with a single offsets array: give `starts` `cells + 2` entries,
count into `starts[c + 2]`, prefix-sum, then use `starts[c + 1]` as the write cursor.
Afterwards cell `c` is `entries[starts[c]..starts[c + 1]]`. The implementer may use a separate
cursor array instead, provided the next point holds.

The three vectors are cleared and resized, never replaced. They allocate only when the
particle count or the cell count exceeds anything seen before.

**Edge and out-of-range positions.** Rust's float-to-integer `as` saturates: NaN and negatives
become 0, huge values become `usize::MAX`. The `min(n - 1)` then puts every possible `f32` in
a valid cell. A position just below `width` whose product rounds up to `nx` lands in the last
cell, which is correct to within the rounding the margin already covers. Positions outside the
world can only come from a direct caller of `prepare`; for those the grid stays panic-free and
ordered, but the "every near neighbour" promise holds only for positions inside the world.
That precondition goes into the trait doc (`neighbours.rs:7-19`).

### 1.5 `for_each_candidate`: a merge with stack cursors only

`Direct`: loop `0..len`, skip `i`.

`Cells { nx, ny }`:

1. `c = cell_of[i]`, `cx = c % nx`, `cy = c / nx`.
2. Columns are `[cx]` if `nx == 1`, else `[cx - 1, cx, cx + 1]` with wrap-around. Rows
   likewise. That is 1, 3 or 9 cells, all distinct.
3. For each non-empty cell, put a `(cursor, end)` pair and the list's first index in fixed
   arrays of 9 on the stack.
4. Repeatedly take the smallest head among the live lists, advance that list, and call
   `visit(j)` unless `j == i`. When a list runs out, move the last live list into its slot.
   Stop when none are live.

A particle is in exactly one cell and the cells are distinct, so heads never tie and the
output is strictly ascending with no repeats. Nothing is written to `self`, which is why
`&self` (`neighbours.rs:25`) is enough.

`i >= len` is a caller error. `Direct` visits everything; `Cells` panics on a bounds check.
Neither is undefined behaviour.

**Measured cost** (prototype, release, the user's machine): the merge is about 11 to 12 ns per
candidate and about 45% of a grid step. `prepare` is negligible (0.05 ms at 20,000). The other
half is the step's own per-pair work, mostly the `f64` square root it takes before it can
reject a pair (`sim.rs:103-106`).

### 1.6 How `Simulation` chooses its search

```rust
// crates/sim/src/sim.rs
pub struct Simulation<N: NeighbourSearch = SpatialGrid> { /* unchanged fields */ }

impl Simulation<SpatialGrid> {
    pub fn new(world: World, rules: RuleSet, particles: Particles, dt: f32) -> Result<Self, SimError>;
}
// impl<N: NeighbourSearch> Simulation<N>: with_search and everything else unchanged
```

Public API changes, all in `gameofme-sim`:

- New export: `SpatialGrid`.
- `Simulation` with no parameter now means `Simulation<SpatialGrid>`, and `Simulation::new`
  builds one.
- The oracle is `Simulation::with_search(world, rules, particles, dt, AllPairs::default())`,
  of type `Simulation<AllPairs>`.
- No method is added to `Simulation`.

**The app.** `crates/app/src/simulation.rs` names only `Simulation` (`:40`, `:56`) and
`Simulation::new` (`:45`). It gets the grid with no source change and still contains no
simulation logic. Because the states are bit-identical, the picture for a given seed is the
same at every step. A test proves that (section 3.4), so this milestone needs only a smoke
launch through the `run-app` skill, not a person at the window.

**The default particle count stays at 1,000** in this design. Raising it changes what is drawn
and is a decision for the user (open decision 1).

### 1.7 The benchmark

`crates/sim/Cargo.toml` gains a target and no dependency:

```toml
[[bench]]
name = "step"
harness = false
```

`crates/sim/benches/step.rs` is a plain `fn main` that uses `std::time::Instant`. It is a
separate crate target that links the library, so the library itself still never reads a clock.

```bash
cargo bench -p gameofme-sim --bench step
```

- Cargo passes `--bench` to the binary. With that flag it runs the full benchmark. Without it
  (for example under `cargo test --all-targets`) it runs a tiny smoke pass of 200 particles
  and a few steps, so it can never turn a test run into a 30-second wait. Other arguments are
  ignored.
- Setup per row: seed 1, 6 colours, default `Params`, rules drawn before the spawn as the app
  does (`crates/app/src/simulation.rs:40-44`), `dt` 1/60.
- Warm-up: 300 steps with the grid. Particle life clusters, and clustered cells are what a
  running app pays for; the uniform start flatters the grid.
- Then an `AllPairs` twin is built from the warmed state with `with_search`. Both run the same
  first few steps and the benchmark panics if their states differ, so the two columns are
  known to be the same work.
- Timed steps: grid 300 / 100 / 30 at 1k / 5k / 20k; all-pairs 60 / 10 / 3. Each step is timed
  alone and the median is reported.

Output, two tables:

```text
constant density (1,440 world units^2 per particle, 16:9), seed 1, after 300 warm-up steps
particles  world        cells    grid ms/step  all-pairs ms/step  speed-up  of 16.7 ms
     1000  1600x900     21x11           0.9               4.7        5x          5%
     5000  3578x2012    47x26           4.8             125         26x         29%
    20000  7155x4025    95x53          19              2100        110x        114%

fixed world 1600x900 (the app's default), seed 1, after 300 warm-up steps
     1000  ...
     2000  ...
     5000  ...
```

The numbers shown are the prototype's, rounded; run-to-run spread was up to a factor of two
for all-pairs. The fixed-world table stops at 5,000: at 20,000 in 1600 x 900 each particle has
hundreds of true neighbours and a single grid step took over 300 ms. The whole run should take
about half a minute.

### 1.8 The `RuleSet::weight` row accessor is conditional

`rules.weight(colours[i], colours[j])` runs once per in-range pair and carries an assertion
plus a slice bounds check (`rules.rs:131-138`). The change would be a
`pub(crate) fn row(&self, subject: u8) -> &[f32]` fetched once per particle in the step, with
`row[colours[j] as usize]` per pair. The public `weight` stays checked.

Rule for the implementer: build the benchmark first, then try the accessor. Keep it only if
grid ms/step at 5,000 (constant density) improves by 3% or more in each of three back-to-back
runs, and the full test suite is still bit-identical. Otherwise revert it and record the
measurement. The architect expects it not to qualify: the merge and the square root dominate.

**Outcome (task 6): kept.** The prediction was wrong. In three alternating before/after runs
the grid step at 5,000 particles (constant density) went 6.06 to 5.48, 5.98 to 5.47 and 6.06
to 5.44 ms, an improvement of 8.5% to 10.2%, with every test still bit-identical. All-pairs
gained about 4 to 5% as well.

## 2. Decisions and rejected alternatives

**1. Counting-sort arrays, not a hash map or per-cell `Vec`s.**
Three flat `u32` arrays, reused. Per-cell `Vec`s allocate and scatter memory; a `HashMap`
keyed by cell adds hashing where an array index does, and its iteration order is not
deterministic. Filling in index order gives sorted cells for free.

**2. Exact ascending order is kept, at a known cost.**
The merge costs about 45% of a grid step. Design 01 (decision 5) allowed relaxing to a
tolerance if order proved too slow. Recommended: keep it. 5,000 particles fit in under a third
of a frame, and exact equality is what makes the differential test a one-line assertion
instead of a judgment about tolerances in a chaotic system.

**3. Merge variants tried in the prototype.**
- Scanning nine heads with sentinels: 12 ns per candidate.
- Compacting finished lists (the recommended sketch): about 11 ns, and 8% better on the whole
  step.
- Packing head and list number into one `u64` for a branch-free minimum: slower, 15 ns.
- Copying the cells into a stack buffer and sorting: faster in isolation, no gain on the whole
  step, and it still needs the merge for crowded cells.
- Rejected without building: 2 x 2 cells of twice the radius. Four lists instead of nine, but
  1.8 times the candidates, each costing a square root.

**4. Cell-size margin of 0.1%, with `f64` cell arithmetic.**
Rejected: an exact fit (the rounding gap in 1.3). Rejected: a larger margin such as 5%, which
buys nothing once the bound is covered. Rejected: `f32` cell arithmetic, whose index error is
`n * 2^-24` cells and would need its own analysis on top.
The backlog notes the exact-fit failure was reasoned, not reproduced. The architect did not
reproduce it either: with `f64` indexing it needs a pair straddling the wrap seam within half
an `f32` unit of rounding. The margin is cheap insurance, and the verifier is asked to try
(section 5).

**5. Collapse an axis to 1 cell instead of de-duplicating.**
With 2 cells on an axis, de-duplicating the neighbour list gives "both cells", which is the
whole axis anyway. One cell says the same thing with no special case in the traversal.

**6. A literal all-pairs loop for the 1 x 1 case.**
A 1 x 1 grid would be correct but would still sort and merge one list. The `Direct` branch is
three lines and makes "degrade to all-pairs behaviour" literally true.

**7. The grid is the default type parameter.**
- Rejected: keep `AllPairs` as the default and have the app name `Simulation<SpatialGrid>`.
  The easy path would stay the slow one, and the headless runner and evolution code in later
  milestones would each have to remember to opt in.
- Rejected: a runtime enum of searches in a non-generic `Simulation`. It would stop test-only
  searches such as `NearPlusExtras` (`crates/sim/tests/determinism.rs:377-411`) from plugging
  in.
- A side effect worth having: every existing `Simulation::new` test now runs through the grid.

**8. Bench target, not an example.**
`cargo bench` always uses the optimised profile; `cargo run --example` without `--release`
would print misleading numbers. Rejected: Criterion, which is a dependency tree for something
a median of `Instant` readings covers.

**9. Deliberately left out.**
- Raising the app's particle count or world size.
- Any change to the step's per-pair arithmetic. One candidate for later: about 60% of grid
  candidates are out of range, and each is rejected only after an `f64` square root. A
  conservative squared-distance pre-check could skip most of those and would speed up both
  searches equally.
- Parallel force computation. The step already permits it (forces read only old state).
- Reordering particles by cell for cache locality. It would change index order, and index
  order is the determinism anchor.
- A `Simulation::search()` accessor, metrics, and the headless runner (milestone 4).
- The milestone's harness feature (format and clippy hooks). That is settings work for the
  orchestrator, not an implementer task.

## 3. Verification

Gate for every task: `cargo test -p gameofme-sim`, `cargo clippy --all-targets -- -D warnings`,
`cargo fmt --check`. Tasks that touch the app run `cargo test` for the workspace.

No headless metrics exist yet (milestone 4). Behaviour is asserted as exact state equality
against the oracle, which is stronger than any metric.

### 3.1 Unit tests in `grid.rs`

- `layout` returns the table in 1.3, plus: `len` 0 and 1 give `Direct`;
  `len = u32::MAX as usize + 1` gives `Direct` (no allocation needed, the function is pure);
  radius NaN, infinity, negative and `f32::MAX` give `Direct`; a `1e-3` world with radius
  `1e-4` gives a real grid; `f32::MAX / 4` and `f32::MIN_POSITIVE` world sizes do not panic.
- No layout exceeds 4096 per axis or `2^20` cells, over a sweep of sizes, radii and counts.
- After `prepare`: every particle appears exactly once in `entries`; each cell's list is
  strictly ascending; `cell_of` agrees with the list it is in.
- Edge positions: `(0, 0)`, the largest `f32` below `width` and below `height`, and points
  exactly on interior cell boundaries all get a valid cell.
- Hostile positions passed straight to `prepare` (NaN, infinities, negative, far outside): no
  panic, and candidates are still ascending and unique.
- Steady state: after one `prepare`, a hundred more with the same sizes leave the pointer and
  capacity of all three vectors unchanged.
- Shrinking and growing: `prepare` with 500 positions, then 3, then 500, then a radius that
  flips the layout to `Direct` and back; candidates are right each time.
- Before any `prepare`, nothing is visited (as `AllPairs`, `neighbours.rs:88-90`).

### 3.2 Candidate contract tests, `crates/sim/tests/grid_differential.rs`

For each shape in 3.3 and several seeds: spawn, `prepare`, and for every `i` collect the
candidates. Assert:

- strictly ascending, all below `len`, never `i`;
- every `j` whose distance is below the radius is present, using the same `f64` distance as
  the step (the pattern at `determinism.rs:399-403`);
- the layout from `cells()` is in the class the case intends (both axes 3 or more, one axis 1,
  or 1 x 1). Without this a case could silently test the fallback against itself.

One hand-built case puts every particle within one radius of the corner seam, half on each
side of both edges, so every near pair crosses a wrap.

### 3.3 Differential tests, same file

Two simulations from identical inputs, one `Simulation<SpatialGrid>` and one
`Simulation<AllPairs>`. After every step: equal step count, equal colours, and positions and
velocities equal by `to_bits` (the helpers at `determinism.rs:27-40`; copy them, since
integration test files do not share code).

| Case | World | `r_attract` | Why |
|---|---|---|---|
| general | 500 x 400 | 75 | ordinary grid |
| app default | 1600 x 900 | 75 | exact multiple on one axis |
| minimum grid | 226 x 226 | 75 | 3 x 3: all nine cells are the whole world |
| exact three radii | 225 x 225 | 75 | margin forces the fallback |
| two cells would fit | 200 x 200 | 75 | the duplicate-visit case from the backlog |
| radius over the world | 50 x 50 | 75 | radius larger than the world |
| wide strip | 2000 x 100 | 75 | 26 x 1 |
| tall strip | 100 x 2000 | 75 | 1 x 26 |
| three by many | 300 x 2000 | 75 | an axis with exactly 3 cells |
| budget-limited | 1000 x 1000 | 3 | cells wider than the radius |
| huge world | 1e30 x 1e30 | 75 | cap on cell count |
| tiny world | 1e-3 x 1e-3 | 1e-4 | small-scale floats |
| zero radius | 500 x 400 | 0 | nothing interacts |
| maximum radius | 500 x 400 | `f32::MAX` | fallback |

- Radii scale with the case: `r_repel = r / 3`, `r_peak = r / 3 * 2` (in that order;
  `r * 2.0` overflows for `f32::MAX`).
- Particle counts 0, 1, 2, 3, 10, 97 and 300; at least 4 seeds per case; at least 100 steps.
- One long run: 300 particles, 500 x 400, 1,500 steps. A single differing bit grows to a
  visible difference well within that.
- All particles at one point, and all in one cell, through the grid.
- Each case asserts that some velocity is non-zero where interaction is expected, so equality
  is not vacuous.
- Budget: the file should finish in about 15 seconds in the dev profile. Trim seeds or the
  largest count to fit, but do not drop a shape.

### 3.4 `set_rules` and the default swap

In `crates/sim/tests/determinism.rs`:

- `set_rules_radius_reaches_prepare`: a test-only search that records the radius it was given
  (an `Rc<Cell<f32>>`, as `NearPlusExtras` does for its counters). Step with `r_attract` 75
  and assert 75 was seen; `set_rules` with 30; step; assert 30.
- `grid_follows_radius_changes_mid_run`: grid and oracle twins, 300 particles in 500 x 400.
  Apply the same `set_rules` to both through the sequence 75, 20, 400, 0, 75, with 40 steps
  each. States are equal after every step. This crosses grid, finer grid, fallback and back.
- The two existing seam tests build their reference with `Simulation::new`
  (`determinism.rs:429`, `:472`). After the swap that is the grid, so both must change to
  `with_search(..., AllPairs::default())` or they stop comparing against the oracle.

In `crates/app/src/simulation.rs`, one test: `build_simulation(&SimConfig::default(), 1)`,
then an `AllPairs` twin built from its `world()`, `rules()`, `particles()` and `dt()`; 120
steps; `particles()` equal after each. This is the evidence that the picture does not change.

Everything already in `sim.rs`, `determinism.rs` and `verifier_findings.rs` must pass
unchanged apart from the two lines above.

## 4. Implementation tasks, in order

Each ends with the gate in section 3 passing.

1. **Layout and `prepare`.** Files: `crates/sim/src/grid.rs` (new), `crates/sim/src/lib.rs`.
   `SpatialGrid`, `Layout`, `fn layout`, the three constants, `new`, `cells`, and `prepare`
   per 1.3 and 1.4. A temporary `for_each_candidate` may be the direct loop.
   - Done when: the layout, bookkeeping, edge-position, hostile-position and steady-state
     tests of 3.1 pass; `SpatialGrid` is exported; `Cargo.toml` is untouched.
2. **Ordered traversal.** Files: `crates/sim/src/grid.rs`, `crates/sim/src/neighbours.rs` (doc
   sentence only). `for_each_candidate` per 1.5.
   - Done when: the remaining 3.1 tests pass, and an in-module test shows that for 3 x 3,
     26 x 1 and 6 x 5 layouts every `i` gets strictly ascending, unique candidates without
     `i`.
3. **Differential and contract tests.** File: `crates/sim/tests/grid_differential.rs` (new).
   Everything in 3.2 and 3.3, using `with_search` for both sides so it does not depend on
   task 4.
   - Done when: every case in the table exists with its layout-class assertion, all pass, and
     the file runs in about 15 seconds.
4. **Make the grid the default.** Files: `crates/sim/src/sim.rs`,
   `crates/sim/tests/determinism.rs`, `crates/app/src/simulation.rs` (test only). The change
   in 1.6 and the tests in 3.4.
   - Done when: `cargo test` passes for the whole workspace; the two seam tests name
     `AllPairs`; the two `set_rules` tests and the app twin test exist and pass; no non-test
     line of `crates/app` changed.
5. **Benchmark.** Files: `crates/sim/benches/step.rs` (new), `crates/sim/Cargo.toml`. Per 1.7.
   - Done when: `cargo bench -p gameofme-sim --bench step` prints both tables with all rows;
     it panics if the twin states differ; without `--bench` it finishes in under a second;
     `[dependencies]` is still empty; clippy passes with `--all-targets`. Report the actual
     output.
6. **Row accessor, only if it earns its place.** Files: `crates/sim/src/rules.rs`,
   `crates/sim/src/sim.rs`. Per 1.8.
   - Done when: either the accessor is in, with three before-and-after benchmark runs showing
     3% or more and all tests passing, or it is reverted and the report gives the numbers that
     ruled it out.
7. **Documents.** Files: `CLAUDE.md`, `BACKLOG.md`, `docs/design/03-spatial-hash.md`.
   - `CLAUDE.md`: "Current state" (grid is the default, `AllPairs` is the oracle, the
     2,000-particle sentence replaced with measured figures), the bench command under
     "Commands".
   - `BACKLOG.md`: status, and the outcome of each carried-over bullet. Set `done` only after
     the verifier and reviewer pass.
   - This design: append the measured benchmark table and any amendments.
   - Done when: the three files match the code and the benchmark output pasted in is real.

After task 4, a smoke launch with the `run-app` skill confirms the app still starts and steps.

## 5. What the verifier should try to break

- **Mutations that must turn a test red.** Set `CELL_MARGIN` to 1.0 and to 0.9. Allow 2 cells
  on an axis. Drop the wrap on the left or bottom neighbour. Swap `nx` and `ny` in the cell
  index. Fill `entries` in descending order. Remove the `min(n - 1)` clamp. Use `width` for
  both axes. If `CELL_MARGIN = 1.0` survives, say so plainly: it confirms the exact-fit
  failure is still unreproduced, and the margin stays as reasoned insurance.
- **Reproduce the exact-fit failure.** Worlds that are exact multiples of the radius with many
  cells (for example 4096 x 75 wide), particles placed on cell boundaries and one `f32` step
  either side, pairs straddling the wrap seam at a distance one step under the radius.
- **Order and duplicates.** Any `(world, radius, count)` that trips the debug assertion at
  `sim.rs:92-95`, especially axes with exactly 3 cells and strips.
- **Hostile `prepare` calls.** Radius NaN, infinities, negative, subnormal, 0, `f32::MAX`;
  positions NaN, infinite, negative, far outside; the smallest and largest legal worlds; 0, 1
  and 2 positions. No panic, no hang, and no allocation in the hundreds of megabytes
  (`cells()` shows the layout).
- **Stale state.** Alternate `prepare` calls between very different particle counts, radii and
  worlds on one grid, and compare candidates with a fresh grid each time.
- **Steady-state allocation.** Confirm independently that repeated steps do not allocate, for
  example with a counting global allocator in its own test file.
- **Long divergence.** Runs of several thousand steps on seeds the implementer did not use,
  including after `set_rules` changes the radius and the colour count.
- **Vacuous tests.** Check that each differential case really uses the layout it claims, and
  that the oracle tests in `determinism.rs` still construct `AllPairs`.
- **Architecture rules.** `crates/sim/Cargo.toml` has no `[dependencies]` entries; no
  `Instant` or `SystemTime` under `crates/sim/src`; no `unsafe`; no non-test change under
  `crates/app`.
- **The benchmark itself.** Run it three times and report the spread. Check that the
  twin-state check fires if one side is deliberately perturbed.

## 6. Open decisions for the user

Work proceeds on the recommended defaults until the user says otherwise.

1. **Should the app's default particle count rise?** Recommended default: not in this
   milestone.
   - With the world fixed at 1600 x 900, the prototype's grid step took about 0.9 ms at 1,000,
     3.9 ms at 2,000 and 27 ms at 5,000 in the dev profile. The grid performs the same in the
     dev profile as in release. Cost grows with density, so 60 steps per second holds to
     roughly 3,000 in that world.
   - Going further means a larger world at the same density (5,000 in about 3578 x 2012 took
     about 5 ms), which changes the framing and the look.
   - Either change alters what is drawn, so it needs a person at the window. Suggested: a
     separate one-line change to `SimConfig::default()` once the real benchmark table exists,
     with its own look.
2. **Keep bit-exact agreement with the oracle, or trade it for speed?** Recommended default:
   keep it. Ordered traversal costs about 45% of a grid step. With it, 20,000 particles at the
   app's density take about 19 ms per step, just over the 16.7 ms frame; 5,000 take about
   5 ms. If 20,000 at 60 Hz matters soon, the cheaper first move is the squared-distance
   pre-check noted in decision 9, which keeps exactness.
3. **Is 20,000 at 60 steps per second a goal, or only a benchmark row?** Recommended default:
   a benchmark row. The milestone's done-when asks only that the step time is shown. If it is
   a goal, it should become its own backlog item after milestone 4, when metrics exist to
   confirm behaviour is unchanged.

## 7. Results (2026-12-10)

### 7.1 Measured benchmark

`cargo bench -p gameofme-sim --bench step`, final code, Apple M1 Pro, machine not idle (load
average about 5). The verifier repeated it three times; every row varied by less than 3%.

```text
constant density (1,440 world units^2 per particle, 16:9), seed 1, after 300 warm-up steps
particles  world        cells    grid ms/step  all-pairs ms/step  speed-up  of 16.7 ms
     1000  1600x900     21x11            1.09               4.31      4.0x          7%
     5000  3578x2012    47x26            5.52                120       22x         33%
    20000  7155x4025    95x53            22.0               2073       94x        132%

fixed world 1600x900 (the app's default), seed 1, after 300 warm-up steps
particles  world        cells    grid ms/step  all-pairs ms/step  speed-up  of 16.7 ms
     1000  1600x900     21x11            1.09               4.27      3.9x          7%
     2000  1600x900     21x11            4.70               19.9      4.2x         28%
     5000  1600x900     21x11            35.3                135      3.8x        212%

total run time 35.0 s
```

The 20,000-row all-pairs figure is a median of only 3 steps.

### 7.2 Verification

The verifier applied 36 mutations one at a time (28 to the grid, 6 to the step, 2 to
`RuleSet::row`). The implementer's tests killed 33. The survivors:

- **Cell index computed in `f32` instead of `f64`.** Nothing detects it, including adversarial
  tests written for the purpose. The choice of `f64` is reasoned, not tested.
- **`len < 2` guard removed.** Harmless in behaviour, but it contradicted section 1.3. Now
  pinned by `verifier_grid::fewer_than_two_particles_never_get_a_grid`.
- **`d > r_attract` instead of `>=` in the step.** Equivalent, since the force is exactly 0 at
  `r_attract`; not part of this change.

Other findings:

- **The exact-fit failure was not reproduced.** With `CELL_MARGIN` at 1.0, 5,000 particles
  placed on and around cell boundaries in seven exact-multiple worlds (one 4096 radii wide)
  missed no neighbour. `CELL_MARGIN = 1.0` is caught only by exact layout assertions. The
  margin stays as reasoned insurance; it costs about 9% more candidates on the app's 900-high
  axis.
- **`huge_world_matches_all_pairs` cannot detect neighbour-cell errors.** In a 1e30 world `f32`
  cannot place two particles within 75 of each other in different cells. The case proves the
  cell-count cap and same-cell merging only.
- **A wrong weight row or column is guarded by one test,**
  `sim::tests::weight_is_the_force_on_the_subject_from_the_other`. Differential tests cannot
  see this class of error because both sides share the step.
- **Steady-state steps allocate nothing,** confirmed with a counting allocator in
  `crates/sim/tests/verifier_grid_alloc.rs` (the only `unsafe` in the crate, in test
  scaffolding).
- Long runs (3,000 steps on fresh seeds; 3,600 steps with 24 `set_rules` calls changing radius
  and colour count) stayed bit-identical.

### 7.3 Amendments made while building

- NaN and negative radii get an explicit `Direct` guard (section 1.3).
- Three sparse differential cases (budget-limited, huge world, tiny world) use hand-placed
  spawns or scaled parameters, because a uniform spawn made them vacuous.
- The corner-seam contract case asserts that more than half of near pairs cross a wrap, not
  all of them: same-quadrant pairs do not.
- Tests and the benchmark read the layout from a second "probe" grid prepared with the same
  inputs, because `Simulation` has no accessor for its search.
