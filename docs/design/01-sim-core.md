# Milestone 1 design: simulation core (`crates/sim`)

> Note: after this was written the backlog was reordered. Where this document says
> "milestone 2" it means the spatial hash, which is now milestone 3.

No files were changed. I read `/Users/maximpodkolzin/dev/rust/gameofme/CLAUDE.md`, `BACKLOG.md`, both manifests, `crates/sim/src/lib.rs` (crate doc only) and `Cargo.lock`. I logged the decision, the numeric traps and a handoff to the harness under task `sim-core` (#339 to #341).

**Summary:** `gameofme-sim` stays at zero dependencies. It gets its own two-field `Vec2`, its own SplitMix64 generator, struct-of-arrays particles, a runtime colour count, and a step that computes all forces from the old state and then integrates in place. Neighbour search sits behind a small trait so milestone 2 can swap it.

## 1. The design

Everything is in `crates/sim`. `crates/sim/Cargo.toml` is not touched.

### Module layout (`/Users/maximpodkolzin/dev/rust/gameofme/crates/sim/src/`)

| File | Contents |
|---|---|
| `lib.rs` | crate doc, `mod` declarations, re-exports of every public type below |
| `vec2.rs` | `Vec2` |
| `rng.rs` | `Rng` (SplitMix64) |
| `world.rs` | `World`: size, wrap, shortest displacement |
| `rules.rs` | `Params`, `RuleSet`, `force` |
| `particles.rs` | `Particles`, seeded spawning |
| `neighbours.rs` | `NeighbourSearch` trait, `AllPairs` |
| `sim.rs` | `Simulation`, `step` |
| `error.rs` | `SimError` |
| `../tests/determinism.rs` | integration tests through the public API only |

### Public API

```rust
// vec2.rs
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 { pub x: f32, pub y: f32 }
impl Vec2 {
    pub const ZERO: Vec2;
    pub const fn new(x: f32, y: f32) -> Vec2;
    pub fn is_finite(self) -> bool;
}
// impl Add, Sub, AddAssign, Mul<f32>. Nothing else. No length(), see 1.3.

// rng.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng { state: u64 }
impl Rng {
    pub fn new(seed: u64) -> Rng;                 // state = seed, no scrambling
    pub fn next_u64(&mut self) -> u64;            // SplitMix64, see below
    pub fn next_f32(&mut self) -> f32;            // [0, 1): (next_u64() >> 40) as f32 * (1.0 / 16_777_216.0)
    pub fn next_below(&mut self, n: u32) -> u32;  // (((next_u64() >> 32) * n as u64) >> 32) as u32; n == 0 returns 0
}

// world.rs
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct World { width: f32, height: f32 }
impl World {
    pub fn new(width: f32, height: f32) -> Result<World, SimError>; // finite, > 0, <= f32::MAX / 4
    pub fn width(&self) -> f32;
    pub fn height(&self) -> f32;
    pub fn wrap(&self, p: Vec2) -> Vec2;          // result in [0, w) x [0, h) for any finite input
    pub fn delta(&self, from: Vec2, to: Vec2) -> Vec2; // shortest displacement across the torus
}

// rules.rs
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub r_repel: f32, pub r_peak: f32, pub r_attract: f32,
    pub force_strength: f32, pub friction: f32, pub max_speed: f32,
}
impl Default for Params { /* 25, 50, 75, 100, 2.0, 200 */ }
impl Params {
    pub fn validate(&self) -> Result<(), SimError>;
    // all six finite and >= 0, and r_repel <= r_peak <= r_attract. Zero is allowed everywhere.
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuleSet { colours: usize, matrix: Vec<f32>, params: Params }  // private fields
impl RuleSet {
    pub const MAX_COLOURS: usize = 256;
    pub fn new(colours: usize, matrix: Vec<f32>, params: Params) -> Result<RuleSet, SimError>;
    // 1 <= colours <= 256, matrix.len() == colours * colours, every weight finite and in [-1, 1], params valid
    pub fn random(colours: usize, params: Params, rng: &mut Rng) -> Result<RuleSet, SimError>;
    // weights drawn in row-major order as next_f32() * 2.0 - 1.0
    pub fn colours(&self) -> usize;
    pub fn params(&self) -> &Params;
    pub fn matrix(&self) -> &[f32];                        // row-major, length colours^2
    pub fn weight(&self, subject: u8, other: u8) -> f32;   // matrix[subject * colours + other]
}

/// Signed force magnitude at distance d. Positive pulls the subject toward the other particle.
pub fn force(d: f32, weight: f32, p: &Params) -> f32;

// particles.rs
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Particles { positions: Vec<Vec2>, velocities: Vec<Vec2>, colours: Vec<u8> }
impl Particles {
    pub fn new(positions: Vec<Vec2>, velocities: Vec<Vec2>, colours: Vec<u8>) -> Result<Particles, SimError>;
    // equal lengths, every component finite
    pub fn spawn_uniform(world: &World, count: usize, colours: usize, rng: &mut Rng) -> Result<Particles, SimError>;
    pub fn len(&self) -> usize;
    pub fn is_empty(&self) -> bool;
    pub fn positions(&self) -> &[Vec2];
    pub fn velocities(&self) -> &[Vec2];
    pub fn colours(&self) -> &[u8];
}

// neighbours.rs
pub trait NeighbourSearch {
    /// Called once per step, before any query, with the positions the step reads.
    fn prepare(&mut self, world: &World, positions: &[Vec2], radius: f32);
    /// Calls `visit(j)` for candidate neighbours of particle `i`.
    fn for_each_candidate<F: FnMut(usize)>(&self, i: usize, visit: F);
}
#[derive(Debug, Clone, Default)]
pub struct AllPairs { len: usize }   // prepare stores positions.len(); visits 0..len skipping i

// sim.rs
#[derive(Debug, Clone)]
pub struct Simulation<N: NeighbourSearch = AllPairs> { /* world, rules, particles, dt, search, forces: Vec<Vec2>, steps: u64 */ }
impl Simulation<AllPairs> {
    pub fn new(world: World, rules: RuleSet, particles: Particles, dt: f32) -> Result<Self, SimError>;
}
impl<N: NeighbourSearch> Simulation<N> {
    pub fn with_search(world: World, rules: RuleSet, particles: Particles, dt: f32, search: N) -> Result<Self, SimError>;
    pub fn step(&mut self);
    pub fn particles(&self) -> &Particles;
    pub fn world(&self) -> &World;
    pub fn rules(&self) -> &RuleSet;
    pub fn set_rules(&mut self, rules: RuleSet) -> Result<(), SimError>; // every particle colour must be < rules.colours()
    pub fn dt(&self) -> f32;
    pub fn step_count(&self) -> u64;
}

// error.rs
#[derive(Debug, Clone, PartialEq)]
pub enum SimError {
    InvalidWorld, InvalidParams, InvalidMatrix, InvalidColourCount,
    InvalidParticles, ColourOutOfRange, InvalidTimestep,
}
// impl Display and std::error::Error by hand. No thiserror.
```

`Simulation::with_search` validates that `dt` is finite and > 0 and that every particle colour is `< rules.colours()`. It then passes every position through `world.wrap`, so positions are in range from step 0.

### 1.1 The neighbour-search contract

An implementation of `for_each_candidate(i, visit)` must:

- visit every `j != i` whose `world.delta` distance from `i` is below `radius`;
- visit each `j` at most once, and it may visit extra `j` that are further away;
- visit in **strictly ascending `j`**.

The step applies the exact distance test and the force itself, so every implementation shares the per-pair arithmetic. The ascending-order rule is what makes the sums bit-identical (see decision 5).

### 1.2 The matrix convention

`weight(subject, other)` is the weight used when computing the force **on** a particle of colour `subject` **from** a neighbour of colour `other`. Positive means the subject is pulled toward the other. `CLAUDE.md` says "(source, target)" without saying which one moves, so the API avoids those words (see open question 2).

### 1.3 Exact arithmetic the implementer must follow

The parenthesisation and operation order below are load-bearing. Each one avoids a NaN or makes a boundary value exact. Do not "simplify" them, do not use `mul_add`, and do not use `hypot`.

**SplitMix64** (`next_u64`, all arithmetic wrapping):
```rust
self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
let mut z = self.state;
z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
z ^ (z >> 31)
```
I computed these reference outputs independently:
- seed 0 gives `0xE220A8397B1DCDAF`, `0x6E789E6AA1B965F4`, `0x06C45D188009454F`;
- seed 1234567 gives `0x599ED017FB08FC85`, `0x2C73F08458540FA5`, `0x883EBCE5A3F27C77`.

**Force** (every denominator is > 0 because of the branch that guards it):
```rust
if d >= p.r_attract { 0.0 }
else if d < p.r_repel { d / p.r_repel - 1.0 }
else if d < p.r_peak { weight * ((d - p.r_repel) / (p.r_peak - p.r_repel)) }
else { weight * ((p.r_attract - d) / (p.r_attract - p.r_peak)) }
```
`weight * (a / a)` is exactly `weight`; `(weight * a) / a` is not always.

**Wrap, per axis** (`x` finite, `w` the world size):
```rust
let r = x % w;
let r = if r < 0.0 { r + w } else { r };
if r >= w { 0.0 } else { r }
```
The last line matters: a tiny negative `x` gives `r + w == w` after rounding.

**Delta, per axis:** `let mut d = to - from; if d > w * 0.5 { d -= w } else if d < -(w * 0.5) { d += w }`. This is exactly antisymmetric: `delta(a, b) == -delta(b, a)`.

**Step:**
1. `search.prepare(&world, positions, params.r_attract)`.
2. For `i` in `0..n` ascending, set `sum = Vec2::ZERO`. For each candidate `j` in the order visited:
   - skip if `j == i`;
   - `dv = world.delta(pos[i], pos[j])`, `d = (dv.x * dv.x + dv.y * dv.y).sqrt()`;
   - skip if `d == 0.0` or `d >= r_attract`;
   - `f = force(d, rules.weight(col[i], col[j]), params)`, then `sum += Vec2::new(dv.x / d, dv.y / d) * f`.
   
   Store `forces[i] = sum`. This phase reads only the old state and writes only `forces`. `forces` is resized to `n` and reused across steps.
3. `damp = (-(friction * dt)).exp()`, computed once per step in a private `fn damping(friction, dt) -> f32`.
4. For `i` in `0..n` ascending, per component:
   - `v = v + (forces[i] * force_strength) * dt` (strength first, then `dt`);
   - `v = v.clamp(-f32::MAX, f32::MAX)`;
   - `v = v * damp`;
   - `v = limit_speed(v, max_speed)`;
   - `disp = (v * dt).clamp(-f32::MAX, f32::MAX)`, per component;
   - `pos = world.wrap(pos + Vec2::new(disp.x % w, disp.y % h))`.
5. `steps += 1`.

**`limit_speed`** does the length in `f64` so the squares cannot overflow:
```rust
let (x, y, m) = (v.x as f64, v.y as f64, max as f64);
let s2 = x * x + y * y;
if s2 > m * m { let k = m / s2.sqrt(); Vec2::new((x * k) as f32, (y * k) as f32) } else { v }
```

**Spawn** (`spawn_uniform`), for `i` in `0..count`, three draws in this order:
- `x = rng.next_f32() * width`;
- `y = rng.next_f32() * height`;
- `colour = rng.next_below(colours as u32) as u8`.

Position is `world.wrap(Vec2::new(x, y))`, because `f * w` can round up to `w`. Velocity is zero. It returns `InvalidColourCount` unless `1 <= colours <= 256`.

## 2. Decisions and rejected alternatives

**1. Data layout: struct of arrays.**
- The force loop reads only positions and colours and the renderer reads only positions and colours, so velocities stay out of both caches.
- Bevy gets `&[Vec2]` and `&[u8]` it can iterate or upload directly; `Vec2` is `#[repr(C)]` for that reason.
- Milestone 2's grid indexes positions by particle index, and index order is the determinism anchor.
- Layout has no effect on bit-for-bit results. Only operation order does.
- Rejected: `Vec<Particle>`, which is simpler to write but drags velocity through the hot loop.
- Rejected: one ECS entity per particle, which would put the state inside Bevy and break the core/app rule.

**2. The step reads old state and writes new state without a second particle buffer.**
All forces are computed from the old positions into a scratch `forces` buffer, then each particle is integrated in place from its own state and its own force. This is equivalent to full double buffering at a third of the memory and with no swap. It also means a later parallel force pass cannot change results.
- Rejected: updating particle `i` before computing `i+1` (Gauss-Seidel). The result would depend on index order, and the grid could never match it.

**3. Determinism comes from four things.**
- (a) Our own PRNG.
- (b) Fixed ascending iteration and summation order.
- (c) Only IEEE-exact operations in the per-particle path (`+ - * / sqrt %`), with no FMA and no `hypot`.
- (d) `dt` fixed at construction, so the timestep cannot vary by accident.

The one exception to (c) is `exp`, called once per step. `f32::exp` goes to the platform maths library and is not guaranteed bit-identical across operating systems or Rust versions. The guarantee is therefore "same build, same machine". See open question 1.

**4. RNG: a 10-line SplitMix64 in the crate, no `rand`.**
I checked `rand` 0.10.5 in the local registry:
- `StdRng` and `SmallRng` are documented as non-portable ("algorithms may be changed in any release");
- sampling moved to a new `RngExt` trait (`random`, `random_range`), with `Rng` now the core trait re-exported from `rand_core`;
- 0.10.5 does export a named `Xoshiro256PlusPlus`, but the float and range sampling on top of it is still library code that can change between 0.x releases.

Owning the generator and the float conversion, frozen by a golden-vector test, removes that risk and keeps the crate dependency-free. The one-word state is also trivial to serialise and fork for evolution later.
- Rejected: `rand` + `rand_pcg`. It works, but adds two dependencies to draw uniform floats.
- Rejected: xoshiro256++. Better statistics than we need for spawning; it can replace SplitMix64 later behind the same type if evolution needs it.

**5. Ascending-`j` summation is part of the neighbour contract.**
Float addition is not associative. If the grid sums neighbours in cell order, it differs from the naive loop in the last bit, and the system is chaotic, so the two diverge visibly within a few hundred steps. With the order fixed, "the grid and the naive search give the same state" in milestone 2 can be tested as exact equality over long runs.
- Cost: milestone 2 must emit candidates in index order, for example by sorting each candidate list.
- If that proves too slow, the milestone 2 architect can relax it to single-step comparison with a tolerance. This design allows either.

**6. Neighbour seam: a generic trait with a default type parameter.**
`Simulation<N = AllPairs>` means the app and tests write `Simulation::new(...)` and never see the parameter. Milestone 2 adds one type and builds two simulations to compare. Static dispatch keeps the inner loop inlinable.
- Rejected: two separate step functions, which would duplicate the per-pair arithmetic that must stay identical.
- Rejected: `Box<dyn NeighbourSearch>`, a virtual call per candidate for no benefit.

**7. No `glam`; a 30-line `Vec2`.**
- Milestone 1 needs add, subtract and scale.
- Bevy 0.20 locks `glam` 0.33.12 while 0.34.3 is already out, so a core that exposes `glam` types has its version dictated by Bevy.
- Cargo unifies features across the workspace, so the app's build could switch `glam` features on underneath the core. That is the kind of silent arithmetic change determinism forbids.
- The app converts with `bevy::math::Vec2::new(p.x, p.y)`.
- `Vec2` deliberately has no `length()`, so nobody reaches for an overflow-prone one.

**8. Colour count is a runtime value.**
`RuleSet` holds `colours: usize` and a flat row-major `Vec<f32>`. A const generic would make every colour count a different type, which a file loader cannot produce and evolution cannot mutate (adding a colour would change the type). Particle colours are `u8` indices, capped at 256.
- Fields are private behind a validating constructor, so a `RuleSet` that exists is valid. Milestone 4 can add serde through `try_from` without changing the type.
- Rejected: `Vec<Vec<f32>>`, which permits ragged rows and adds an indirection.

**9. The simulation owns its rule set and `dt`.**
Colour validity is checked once at construction and at `set_rules`, not every step. `set_rules` is the hook for the live editor and dynamic rules. World size and `dt` are not part of `RuleSet`; whether a rule file carries them is a milestone 4 decision.
- Rejected: passing `&RuleSet` and `dt` to every `step`. It is more flexible, but it makes a per-step mismatch possible and makes "fixed timestep" a convention.

**10. Degenerate inputs.**

| Input | Behaviour |
|---|---|
| Non-finite or negative parameter, non-finite position, `dt <= 0` or non-finite, weight outside [-1, 1] | Rejected by the constructor with `SimError`. `step` itself never fails. |
| Two particles at the same position | The pair contributes no force (`d == 0` is skipped). Deterministic and NaN-free. Two coincident particles of the same colour and velocity stay together; seeded spawning makes this vanishingly unlikely. Rejected: an arbitrary push direction derived from indices, which invents physics. |
| Zero radii | Allowed. The strict comparisons in `force` make every zero-width segment unreachable. `r_attract == 0` means no interaction. |
| Zero particles, one particle | `step` is a no-op on state apart from the counter; one particle only drifts and damps. |
| Very large `dt` or strength | Any finite valid input gives finite output, by the clamps and ordering in 1.3. The result is physically meaningless (particles teleport) but never NaN, and speed stays at or below `max_speed`. |
| `r_attract` larger than half the world | Allowed. Each pair interacts through its nearest image only. |

## 3. Verification

Unit tests live beside each module; integration tests are in `crates/sim/tests/determinism.rs`. No headless metrics exist yet (milestone 4), so behaviour is asserted on state directly.

Determinism tests compare two runs with each other. They do not hard-code expected floats, because of the `exp` caveat. RNG and spawn golden values are safe to hard-code.

**Done-when: identical state for same seed, rules and step count**
- `same_seed_same_state`: two simulations built from seed S (spawn 300 particles, `RuleSet::random` with 6 colours, default params, dt 1/60), 200 steps each; positions and velocities compared by `to_bits`, colours by value.
- `different_seed_different_state`: guards against the test passing because nothing moves.
- `clone_then_step_matches`: clone mid-run, step both, compare bits. Proves there is no hidden state.
- `rng_matches_reference_vectors`: the two seeds in 1.3.
- `spawn_is_reproducible_and_in_bounds`: same seed twice gives equal `Particles`; every position is in `[0, w) x [0, h)`; every colour is `< colours`.

**Done-when: force at each radius boundary** (default params, weight 0.5 and -0.5)
- `d = 0` gives -1; `d = r_repel` gives 0; `d = r_peak` gives exactly the weight; `d = r_attract` gives 0; beyond gives 0.
- Midpoints: `d = 12.5` gives -0.5; `37.5` gives weight/2; `62.5` gives weight/2.
- Repulsion below `r_repel` is independent of weight.
- Degenerate shapes: all radii zero; `r_repel == r_peak`; `r_peak == r_attract`; all three equal. Output finite for d in {0, r, 2r}.

**Done-when: wrapping across an edge**
- `wrap` of `-1e-9`, of exactly `w`, of `w + 1`, of `-w - 1`, and of `f32::MAX` all land in `[0, w)`.
- `delta` across the seam: in a 100-wide world, from x=99 to x=1 is +2, and the reverse is -2; antisymmetry checked over a few hundred random pairs.
- `particle_moves_across_edge`: one particle near the right edge with rightward velocity, zero friction, reappears on the left at the expected x.
- `particles_interact_across_edge`: two particles at x=1 and x=99, positive weight, one step; their velocities point toward each other through the seam.

**Done-when: zero and one particle**
- Zero particles: 10 steps, no panic, `len() == 0`, `step_count() == 10`.
- One particle at rest stays put with zero velocity; one particle with velocity `v`, friction `f`, after one step has velocity `v * exp(-f * dt)` within 1e-6 relative and has moved accordingly.

**Done-when: no NaN with extreme parameters**
- `extreme_parameters_stay_finite`: 50 particles, 100 steps, for each of:
  - `force_strength = f32::MAX`;
  - `dt = 1e30`;
  - `max_speed = f32::MAX` with `dt = 1e30`;
  - `friction = 0`; `friction = f32::MAX`;
  - all radii 0; `r_attract = f32::MAX`;
  - a 1e-3 world; a 1e30 world.
  
  After every step all components are finite, positions are in bounds, and speed is `<= max_speed * (1.0 + 1e-6)`.
- `coincident_particles_stay_finite`: all particles at one point.
- `isolated_particle_with_overflowing_strength_times_dt`: one particle, `force_strength = f32::MAX`, `dt = 1e30`. This is the `0 * inf` case.
- Constructor rejections: NaN and negative params, unordered radii, wrong matrix length, weight 1.5, 0 and 257 colours, mismatched particle vector lengths, colour out of range, `dt` of 0 or NaN, world size 0 or infinite.

**Seam for milestone 2**
- `reversed_order_search_differs_or_contract_test`: a test-only `NeighbourSearch` that wraps `AllPairs` and also visits extra far-away candidates in ascending order gives bit-identical state to `AllPairs` over 100 steps. This proves the step, not the search, owns the distance filter.

**Gate for every task:** `cargo test -p gameofme-sim`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`.

## 4. Implementation tasks, in order

Tasks 2, 3 and 4 depend only on task 1 and could run in parallel, but they all touch `lib.rs`, so run them in sequence unless worktrees are in use. Each task ends with the gate above passing, and adds its `mod` line and re-exports to `lib.rs`.

1. **`vec2.rs`, `rng.rs`, `error.rs`.** `Vec2` with the four operators, `Rng` as specified, and the `SimError` enum with `Display` and `Error`.
   - Done: reference-vector test passes for both seeds; `next_f32` is in `[0, 1)` over 10k draws; `next_below(n)` is `< n` and `next_below(0) == 0`; operator tests pass.
2. **`world.rs`.** `World::new`, `wrap`, `delta` with the exact per-axis code in 1.3.
   - Done: the wrap and delta tests in section 3 pass, including the `-1e-9` and `f32::MAX` cases and antisymmetry.
3. **`rules.rs`.** `Params` with `Default` and `validate`, `RuleSet` with `new`, `random` and accessors, and `force` with the exact branches in 1.3.
   - Done: all boundary, midpoint and degenerate-shape force tests pass; constructor rejection tests pass; `RuleSet::random` with the same seed twice is equal and all weights are in [-1, 1].
4. **`particles.rs`.** `Particles::new`, `spawn_uniform` and accessors.
   - Done: `spawn_is_reproducible_and_in_bounds` passes; `count == 0` gives an empty value; length-mismatch and non-finite inputs are rejected.
5. **`neighbours.rs`.** The trait with its contract written as the doc comment (copy 1.1), and `AllPairs`.
   - Done: a test that `AllPairs` after `prepare` on 5 positions visits exactly `0..5` minus `i`, in ascending order, for each `i`; with 0 and 1 positions it visits nothing.
6. **`sim.rs`.** `Simulation` with `new`, `with_search`, `step`, `set_rules` and accessors, following the step order in 1.3 exactly, with `damping` and `limit_speed` as private functions.
   - Done: unit tests for `limit_speed` (below the cap unchanged, above the cap scaled, `f32::MAX` components finite, cap of 0 gives zero); the zero-particle and one-particle tests; the two edge tests; constructor rejection of bad `dt` and out-of-range colours; `set_rules` rejects a rule set with too few colours.
7. **`tests/determinism.rs` and docs.** The determinism, extreme-parameter, coincident and extra-candidate tests from section 3, using only the public API. Then:
   - extend the crate doc in `lib.rs` with a short usage example that compiles as a doctest;
   - update "Current state" in `CLAUDE.md`;
   - set milestone 1 to `done` in `BACKLOG.md` only after the verifier and reviewer pass.
   - Done: every test in section 3 exists and passes; the doctest passes; the full gate passes on the whole workspace.

**Deliberately left out:**
- serde derives and the file format (milestone 4);
- any spatial structure (milestone 2);
- metrics, a state checksum, a headless binary, benchmarks;
- parallelism;
- non-uniform spawn patterns, initial velocities, per-colour counts;
- adding or removing particles after construction;
- anything in `crates/app`.

## 5. Open questions for the user

1. **Should determinism hold across machines, or only on one build?** The single call to `f32::exp` per step is the only operation that can differ between platforms or Rust versions. I designed for "same build, same machine", which meets the done-when condition and keeps zero dependencies. If evolution results or saved runs must reproduce across machines, the fix is small: add the pure-Rust `libm` crate (already in `Cargo.lock` through Bevy) and call it inside the one `damping` function. Tell me if you want that now.
2. **Matrix index convention.** I fixed `weight(subject, other)` as "force on `subject` from `other`, positive attracts". `CLAUDE.md` says "(source, target)" without saying which particle moves. If you want to match the reference's orientation so its published matrices read the same way, a researcher should check it before task 3; otherwise the `CLAUDE.md` wording should be updated to ours.
3. **Colour assignment at spawn.** I chose a random colour per particle from the seeded RNG, so counts per colour vary slightly between seeds. The alternative is round-robin (`i % colours`), which gives exactly equal counts and may make cross-seed metric comparisons in milestones 4 and 5 a little cleaner. Say if you prefer it; it is a one-line change in task 4.
4. **Coincident particles.** Two particles at exactly the same point exert no force on each other and can stay stuck if they share colour and velocity. This cannot realistically arise from seeded spawning, but hand-built or evolved initial states could do it. Is "no force" acceptable, or do you want a deterministic nudge?

## 6. Working answers to the open questions

Set by the orchestrator so implementation can start. Each is a default the user may overturn;
all four are cheap to change later.

1. Determinism holds for the same build on the same machine. Keep `exp` inside the one private
   `damping` function so `libm` can be swapped in later. No dependency is added now.
2. Keep `weight(subject, other)`: the force on `subject` from `other`, positive attracts. We do
   not match the reference's orientation. `CLAUDE.md` is updated to this wording.
3. Spawn assigns a random colour per particle from the seeded RNG.
4. Coincident particles exert no force on each other.

## 7. Amendments after verification

The verifier found three cases at extreme scales where the code followed 1.3 and the design
itself was wrong. These amendments override sections 1 to 3 where they conflict.

1. **Pair distance is computed in `f64`.** In the step, `d` is
   `((dv.x as f64) * (dv.x as f64) + (dv.y as f64) * (dv.y as f64)).sqrt() as f32`.
   The `f32` squares overflowed for pairs further apart than about 1.8e19 and underflowed to
   zero for distinct pairs closer than about 1e-23, and in both cases the pair silently did not
   interact. This matches `limit_speed`, which already uses `f64` for the same reason.
2. **Subnormal parameters are rejected.** `Params::validate` requires each of the six values
   to be finite, `>= 0`, and either zero or a normal number (`x == 0.0 || x.is_normal()`).
   With a subnormal `max_speed` the cap cannot be honoured, because the scaled components
   round to the smallest subnormal and the speed ends up at √2 times the cap.
3. **The speed promise is stated with its tolerance.** After a step, speed is at most
   `max_speed * (1.0 + 1e-6)`. It is not literally "at or below": rounding in the final cast
   leaves it up to about 6e-8 over.
