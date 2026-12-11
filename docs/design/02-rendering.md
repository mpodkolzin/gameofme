# Milestone 2 "Rendering": design

The design is buildable as written and needs no change to the core. It was written by the architect and saved here by the orchestrator.

**How this was verified.** I wrote a scratch prototype of the whole design against Bevy 0.20.1 and the real `gameofme-sim`. It type-checked, its headless tests ran, and the windowed binary ran for 12 seconds with no panic or wgpu error. Nobody has looked at the window, so what is actually drawn is unconfirmed; that is the human checklist in section 3.

The prototype is at `/private/tmp/claude-501/s/966294595541/scratchpad/proto/src/main.rs`. It is a signature reference only: one file, tests that print instead of assert, two compiler warnings. The scratchpad can be cleared, so every signature that matters is repeated below.

**Agentic technique used:** a throwaway prototype as a verification loop. Compiling and running a sketch tests the signatures themselves, where reading source only tests my reading of it.

---

## 1. The design

### 1.1 What the core provides (no additions needed)

All from `/Users/maximpodkolzin/dev/rust/gameofme/crates/sim/src/`:

- `World::new(width: f32, height: f32) -> Result<World, SimError>`, `width()`, `height()`
- `Rng::new(seed: u64) -> Rng`
- `RuleSet::random(colours: usize, params: Params, rng: &mut Rng) -> Result<RuleSet, SimError>`, `colours() -> usize`
- `Particles::spawn_uniform(world: &World, count: usize, colours: usize, rng: &mut Rng) -> Result<Particles, SimError>`
- `Particles::positions() -> &[Vec2]`, `colours() -> &[u8]`, `len()`
- `Simulation::new(world, rules, particles, dt: f32) -> Result<Simulation, SimError>`
- `Simulation::step()`, `particles()`, `world()`, `rules()`, `step_count() -> u64`

`Simulation` is plain owned data, so it is `Send + Sync` and can sit inside a Bevy resource.

Two names collide with Bevy's prelude: `World` and `Vec2`. Import the core's world as `gameofme_sim::World as SimWorld`. Never import the core's `Vec2` by name; read `.x` and `.y` from the slices.

### 1.2 Module layout, `/Users/maximpodkolzin/dev/rust/gameofme/crates/app/src/`

The crate stays binary-only. Each module holds pure functions, thin systems that call them, and one plugin.

| File | Holds | Bevy-free part |
|---|---|---|
| `main.rs` | App assembly only: `DefaultPlugins`, `ClearColor`, the four plugins, seed from argv | `parse_seed` |
| `simulation.rs` | `SimConfig`, `SimState`, `build_simulation`, `SimPlugin` (step, time setup, restart) | `SimConfig`, `build_simulation` |
| `render.rs` | palette, geometry builder, `RenderPlugin` (backdrop, particle mesh) | `particle_geometry` |
| `camera.rs` | `CameraPlugin` (spawn, pan, zoom, reset) | `zoom_scale`, `pan_offset` |
| `hud.rs` | `HudPlugin` (window title) | `format_title` |

No module computes a force, moves a particle or wraps a coordinate. The app's only write to the simulation is `sim.step()` and replacing it wholesale on restart.

### 1.3 `simulation.rs`

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimConfig {
    pub world_width: f32,      // default 1600.0
    pub world_height: f32,     // default 900.0
    pub particles: usize,      // default 1000
    pub colours: usize,        // default 6
    pub steps_per_second: f64, // default 60.0
}
impl Default for SimConfig { /* the values above */ }

pub const MAX_STEPS_PER_FRAME: u32 = 2;

/// Rules are drawn before the spawn, so the rule set for a seed does not depend on the particle count.
pub fn build_simulation(config: &SimConfig, seed: u64) -> Result<Simulation, SimError>;
// SimWorld::new -> Rng::new(seed) -> RuleSet::random(colours, Params::default(), &mut rng)
// -> Particles::spawn_uniform(&world, particles, colours, &mut rng)
// -> Simulation::new(world, rules, particles, (1.0 / steps_per_second) as f32)

#[derive(Resource)]
pub struct SimState { pub sim: Simulation, pub seed: u64, pub config: SimConfig }

pub struct SimPlugin { pub config: SimConfig, pub seed: u64 }
```

`SimPlugin::build` builds the simulation, with `expect` on the built-in config, and inserts `SimState`. It adds three systems:

- `Startup`: `fn configure_time(state: Res<SimState>, mut fixed: ResMut<Time<Fixed>>, mut virt: ResMut<Time<Virtual>>)`
  - `fixed.set_timestep_hz(state.config.steps_per_second)`
  - `virt.set_max_delta(fixed.timestep() * MAX_STEPS_PER_FRAME)`
- `FixedUpdate`: `fn step_simulation(mut state: ResMut<SimState>)`, whose body is `state.sim.step()`.
- `Update`: `fn restart_on_key(keys: Res<ButtonInput<KeyCode>>, mut state: ResMut<SimState>)`. On `keys.just_pressed(KeyCode::KeyR)` it builds a simulation with `state.seed.wrapping_add(1)` and replaces `sim` and `seed`.

### 1.4 `render.rs`

```rust
pub const PARTICLE_RADIUS: f32 = 4.0;   // world units
pub const PARTICLE_SIDES: usize = 8;    // octagon; reads as a disc at this size

/// Linear RGBA for a species: hue = 360 * colour / colours, saturation 0.9, lightness 0.6.
pub fn species_colour(colour: u8, colours: usize) -> [f32; 4];
// Color::hsl(hue, 0.9, 0.6).to_linear().to_f32_array()

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ParticleGeometry {
    pub positions: Vec<[f32; 3]>,   // sides per particle, z = 0
    pub colours: Vec<[f32; 4]>,     // sides per particle
    pub indices: Vec<u32>,          // (sides - 2) * 3 per particle
}
pub fn particle_geometry(particles: &Particles, colours: usize, radius: f32, sides: usize) -> ParticleGeometry;

#[derive(Component)] pub struct ParticleMesh;
pub struct RenderPlugin;
```

Geometry for particle `i`:

- Vertex `k` sits at `(p.x + radius * cos(TAU * k / sides), p.y + radius * sin(TAU * k / sides), 0.0)`.
- The triangle fan is `[base, base + k, base + k + 1]` for `k` in `1..sides - 1`, with `base = i * sides`.

`Startup` system `spawn_scene(mut commands: Commands, state: Res<SimState>, mut meshes: ResMut<Assets<Mesh>>, mut materials: ResMut<Assets<ColorMaterial>>)` spawns two entities:

- Backdrop: `(Sprite::from_color(Color::BLACK, Vec2::new(w, h)), Transform::from_xyz(w / 2.0, h / 2.0, -1.0))`
- Particles: `(ParticleMesh, Mesh2d(meshes.add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()))), MeshMaterial2d(materials.add(ColorMaterial::from_color(Color::WHITE))), NoFrustumCulling)`

`Update` system `update_particle_mesh(state: Res<SimState>, handle: Single<&Mesh2d, With<ParticleMesh>>, mut meshes: ResMut<Assets<Mesh>>)`:

```rust
let Some(mut mesh) = meshes.get_mut(&handle.0) else { return };
let g = particle_geometry(state.sim.particles(), state.sim.rules().colours(), PARTICLE_RADIUS, PARTICLE_SIDES);
mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, g.positions);
mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, g.colours);
mesh.insert_indices(Indices::U32(g.indices));
```

Imports outside the prelude:

- `bevy::asset::RenderAssetUsages`
- `bevy::mesh::{Indices, PrimitiveTopology}`
- `bevy::camera::visibility::NoFrustumCulling`

Three details an implementer could get wrong:

- **Material.** `ColorMaterial::default()` is `AlphaMode2d::Blend`. `ColorMaterial::from_color(Color::WHITE)` is `Opaque`, which is what we want; white multiplies the vertex colours unchanged.
- **Mesh access.** `Assets::<Mesh>::get_mut` returns `Option<AssetMut<'_, Mesh>>`, not `Option<&mut Mesh>`. Mutating through it queues `AssetEvent::Modified`, which triggers the re-upload.
- **Culling.** `NoFrustumCulling` stops Bevy recomputing the mesh's bounding box every frame; `calculate_bounds_2d` skips entities that carry it.

### 1.5 `camera.rs`

```rust
pub const VIEW_MARGIN: f32 = 1.05;
pub const MIN_ZOOM_SCALE: f32 = 0.05;
pub const MAX_ZOOM_SCALE: f32 = 4.0;

/// New projection scale after a scroll. Positive scroll_y zooms in (scale shrinks).
pub fn zoom_scale(current: f32, scroll_y: f32, unit: MouseScrollUnit) -> f32;
// per_unit = Line: 0.1, Pixel: 0.002;  (current * (-scroll_y * per_unit).exp()).clamp(MIN, MAX)

/// Camera translation for a cursor movement in logical pixels: the world follows the cursor.
pub fn pan_offset(cursor_delta: Vec2, world_per_pixel: f32) -> Vec2;
// Vec2::new(-cursor_delta.x, cursor_delta.y) * world_per_pixel

pub struct CameraPlugin;
```

`Startup` system `spawn_camera` spawns:

```rust
(Camera2d,
 Projection::Orthographic(OrthographicProjection {
     scaling_mode: ScalingMode::AutoMin { min_width: w * VIEW_MARGIN, min_height: h * VIEW_MARGIN },
     ..OrthographicProjection::default_2d()
 }),
 Transform::from_xyz(w / 2.0, h / 2.0, 0.0))
```

`Update` system:

```rust
fn pan_zoom_camera(
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    state: Res<SimState>,
    mut last_cursor: Local<Option<Vec2>>,
)
```

- Destructure with `let (mut transform, mut projection) = camera.into_inner();` then `let Projection::Orthographic(ortho) = &mut *projection else { return };`.
- **Zoom:** if `scroll.delta.y != 0.0`, set `ortho.scale = zoom_scale(ortho.scale, scroll.delta.y, scroll.unit)`.
- **Pan:** while `buttons.pressed(MouseButton::Left)` and both `window.cursor_position()` and `*last_cursor` are `Some`, add `pan_offset(now - before, ortho.area.width() / window.width())` to `transform.translation.x` and `.y`. Store the cursor in `last_cursor` while the button is held, and `None` otherwise.
- **Reset:** on `KeyCode::KeyF`, set scale to 1.0 and translation back to the world centre.

Imports outside the prelude:

- `bevy::camera::ScalingMode`
- `bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit}`
- `bevy::window::PrimaryWindow`

### 1.6 `hud.rs` and `main.rs`

```rust
pub fn format_title(seed: u64, particles: usize, fps: f32, steps_per_second: f32) -> String;
// "gameofme | seed 1 | 1000 particles | 60 fps | 60 steps/s"

fn update_title(time: Res<Time<Real>>, state: Res<SimState>,
                mut window: Single<&mut Window, With<PrimaryWindow>>, mut stats: Local<TitleStats>)
// TitleStats { frames: u32, seconds: f32, last_steps: u64 }, #[derive(Default)]
```

`update_title` accumulates frames and `time.delta_secs()`. Every 0.5 s of real time it sets `window.title` and resets the counters. Steps per second is `step_count().saturating_sub(last_steps) / seconds`; the saturation covers the reset to 0 on restart.

`main.rs`:

- `pub fn parse_seed(arg: Option<&str>) -> u64` returns the parsed value, or 1 when the argument is absent or unparseable.
- `main` calls `parse_seed(std::env::args().nth(1).as_deref())`.
- It keeps the existing `DefaultPlugins.set(WindowPlugin { .. })` and adds `.insert_resource(ClearColor(Color::srgb(0.08, 0.08, 0.1)))`.
- It adds `(SimPlugin { config: SimConfig::default(), seed }, RenderPlugin, CameraPlugin, HudPlugin)`.
- The old `setup` system goes, since the camera moves to `camera.rs`.

`/Users/maximpodkolzin/dev/rust/gameofme/crates/app/Cargo.toml` gains `gameofme-sim = { path = "../sim" }`. The workspace `Cargo.toml` is not changed.

### 1.7 Bevy 0.20.1 items verified

**Compiled and executed in the prototype** (headless tests, or the 12-second windowed run):

- Schedules and time: `FixedUpdate`, `Startup`, `Update`; `Time<Fixed>::set_timestep_hz(f64)`, `timestep() -> Duration`; `Time<Virtual>::set_max_delta(Duration)`, `max_delta()`; `Time<Real>::delta_secs()`.
- Test harness: `MinimalPlugins`; `bevy::time::TimeUpdateStrategy::{FixedTimesteps(u32), ManualDuration(Duration)}`; `ButtonInput::<KeyCode>::press`, `just_pressed`, `pressed`.
- Mesh: `Mesh::new(PrimitiveTopology, RenderAssetUsages)`, `insert_attribute`, `insert_indices(Indices::U32(..))`, `Mesh::ATTRIBUTE_POSITION` (Float32x3), `Mesh::ATTRIBUTE_COLOR` (Float32x4), `count_vertices`, `indices`.
- Assets and components: `Assets::<Mesh>::add`, `get_mut`, `get`; `Mesh2d(Handle<Mesh>)`; `MeshMaterial2d(Handle<ColorMaterial>)`; `ColorMaterial::from_color`; `NoFrustumCulling`.
- Scene and colour: `Sprite::from_color(Color, Vec2)`; `ClearColor`; `Color::hsl(..).to_linear().to_f32_array()`.
- Camera: `Camera2d`, `Projection::Orthographic`, `OrthographicProjection::default_2d()`, its fields `scaling_mode`, `scale`, `area: Rect`; `ScalingMode::AutoMin { min_width, min_height }`.
- System parameters and window: `Single<..>`, `Local<..>`, `#[derive(Resource)]`; `Window::cursor_position() -> Option<Vec2>`, `width()`, `title: String`; `PrimaryWindow`; `AccumulatedMouseScroll { unit, delta }`; `MouseScrollUnit::{Line, Pixel}`.

**Read in source only:**

- `run_fixed_main_schedule` and `Time<Virtual>::advance_with_raw_delta` (the clamp), in `bevy_time-0.20.1/src/fixed.rs` and `virt.rs`.
- `calculate_bounds_2d` filtering on `Without<NoFrustumCulling>`, in `bevy_sprite-0.20.1/src/lib.rs`.
- `ColorMaterial`'s default alpha mode, in `bevy_sprite_render-0.20.1/src/mesh2d/color_material.rs`.
- Vertex colours with `ColorMaterial`, in the shipped example `bevy-0.20.1/examples/2d/mesh2d_vertex_color_texture.rs`.
- The default window is 1280x720 logical pixels.

**Not verified by anyone:** what is on screen, the pan direction by feel, and the scroll sign and sensitivity on a macOS trackpad. The two `per_unit` constants are guesses.

---

## 2. Decisions and rejected alternatives

### 2.1 Drawing: one mesh, rebuilt every frame (recommended)

One entity holds one `Mesh2d`. Each frame a pure function turns the core's position and colour slices into vertex buffers.

- **Why:** the ECS holds no second copy of particle state, so there is nothing to keep in sync on restart or when counts change later. The mapping from state to pixels is a pure function, testable without a GPU.
- **Scale:** it is one draw call. At 20,000 particles it is 160,000 vertices and about 5 MB copied per frame, which is small. The spatial hash milestone should not force a redraw of this design.
- **Cost now:** it rebuilds colours and indices every frame, though they only change on restart. That is deliberate; splitting it is an optimisation to make when a profile asks.

Rejected:

- **Entity per particle** (sprite, or shared mesh with six materials). Bevy batches these well and the first version is slightly simpler. But it mirrors the core's arrays into 1,000 or more `Transform`s, needs an index-to-entity map, and needs despawn and respawn logic once counts vary. It also pays per-entity transform propagation, visibility and extraction that we get no use from.
- **Custom instancing.** The right tool at hundreds of thousands of particles, but it means a custom render pipeline against Bevy's most volatile API. Not justified at this scale.
- **Gizmos.** Line-only (no filled discs), immediate-mode, and thousands of circles at dozens of segments each. Fine for a debug overlay, wrong for the main draw.

Sub-decision: octagons, not quads plus a circle texture. No texture, no alpha blending, and the cost is the same loop with a different constant.

### 2.2 Fixed timestep: Bevy counts the steps, the core owns `dt`

- `FixedUpdate` at 60 Hz decides how many times `step()` runs per frame. The core's `dt` is set once at construction from the same `steps_per_second`.
- No Bevy time value is ever passed into the core, so determinism is untouched: state after N steps is the same whatever the frame rate.
- **Slow frames:** `Time<Virtual>` `max_delta` is set to two timesteps (Bevy's default is 250 ms, which would allow 15 catch-up steps). Leftover overstep is always under one timestep, so no frame runs more than 2 steps. The prototype confirmed that a simulated 1-second frame gives exactly 2.
- **Consequence:** an overloaded machine runs the simulation in slow motion at a bounded frame time, with no spiral. The title's `steps/s` drops below 60, which makes this visible.
- **Side effect:** the clamp applies to all virtual time in the app. The title uses `Time<Real>` and the camera uses cursor positions, so neither is affected.
- **No interpolation.** At 60 steps per second on a 60 Hz display it is one step per frame. On 120 Hz a particle moves at most 3.3 world units every other frame. Interpolating would need previous positions kept in the app and a wrap-aware lerp, which is simulation knowledge leaking into the thin layer. If wanted later: keep the previous positions and blend with `Time<Fixed>::overstep_fraction()` using `World::delta`.

Rejected:

- **One step per frame.** Simplest, but the speed would follow the monitor's refresh rate.
- **A hand-written accumulator in `Update`.** It reimplements what `Time<Fixed>` already does.

### 2.3 Dev-build performance: no profile override, default 1,000 particles

I measured instead of estimating: a standalone loop on this machine (Apple M1 Pro, rustc 1.100), world 1600x900, default `Params`, random rules.

| Particles | Dev opt-level 1 (current) | Opt-level 3, debug assertions on | Release |
|---|---|---|---|
| 1,000 | 5.1 to 5.5 ms | 4.6 to 4.8 ms | 3.9 ms |
| 1,500 | 12.0 to 12.2 ms | 11.1 to 11.6 ms | 9.5 ms |
| 2,000 | 25.6 ms | 20.3 ms | 17.1 ms |

- **Opt-level buys about 10%.** The quadratic loop is the limit, not the profile, so the workspace `Cargo.toml` stays as it is.
- **Sim-only override.** Setting opt-level 3 for `gameofme-sim` alone, with the caller at 1, measured about the same as no override: 7.0 and 14.3 ms on a single run, where run-to-run spread is up to 30%. A likely reason is that the generic `Simulation<N>::step` is compiled in the calling crate; I did not confirm that.
- **Default count:** 1,000 particles uses about a third of a 16.7 ms frame. 1,500 uses about 70% before rendering; 2,000 does not fit.
- **Caveat:** these are standalone numbers on one machine. In the app, Bevy's threads compete for cores. The in-app check is the title reading 60 steps/s (checklist item 6).

### 2.4 Toroidal world on screen

- **Coordinates:** core coordinates are Bevy world coordinates, unchanged: x right, y up, no offset or flip. The core has no notion of "up", so there is nothing to convert and nothing to test.
- **World size:** 1600x900, matching the default window's 16:9. With `r_attract` 75 and 1,000 particles that is about 12 neighbours in range per particle at the uniform start, and about 38% of the packing limit set by `r_repel`. This is a judgment for the eye to confirm.
- **Framing:** `ScalingMode::AutoMin` with a 5% margin keeps the whole world visible at scale 1 for any window shape, including after a resize. The prototype gave a view area of 1680x945 for a 1280x720 window. Zoom is then just `scale`.
- **Boundary:** shown as a black backdrop sprite the size of the world on a dark grey clear colour. Without it a wrap looks like a teleport bug, and after panning there is no way to tell where the world is. A sprite needs no per-frame system and no zoom-dependent line width.
- **Left out:** ghost copies across the seam. A disc at the edge overhangs by up to one radius and is not repeated on the other side. Tiling the world 3x3 would be 9x the vertices for a cosmetic gain.

### 2.5 Cheap extras

Included:

- **Seed, fps and steps/s in the window title.** One system. The steps/s figure is the only evidence a person has that the fixed rate holds.
- **`R` restarts with seed + 1.** A few lines.
- **Seed as the first command-line argument** (`cargo run -p gameofme -- 42`). One pure function. A reported seed is useless unless it can be entered again.
- **`F` resets the view.** Two assignments.

Left out: pause, speed control, zoom about the cursor, keyboard panning, a particle-count argument, trimming Bevy's default features. The first four belong to milestone 6.

### 2.6 Where `build_simulation` lives

In the app. It composes four core constructors and contains no simulation logic. The milestone 4 headless runner will want the same composition and may pull it into the core then; moving a pure function is cheap. It already draws the rules before the spawn, which is one of the milestone 1 review items carried in the backlog.

---

## 3. Verification

### 3.1 Automated tests

All are `#[cfg(test)]` modules in `crates/app/src`, with no window or GPU.

**Pure functions**

- `build_simulation`: the same seed twice gives equal `particles()` and equal `rules().matrix()`; a different seed differs.
- `build_simulation`: two configs differing only in `particles` give the same `rules().matrix()`.
- `build_simulation`: `dt()` equals `1.0 / 60.0` as `f32`; an invalid config (0 colours) returns `Err`.
- `species_colour`: six pairwise-distinct colours for `colours = 6`; alpha 1.0; all components finite and in `[0, 1]`; `colours = 0` does not panic.
- `particle_geometry`: lengths are `n * sides`, `n * sides` and `n * (sides - 2) * 3`.
- `particle_geometry`: every index is below the vertex count.
- `particle_geometry`: every vertex of particle `i` is within `radius` (plus epsilon) of its position.
- `particle_geometry`: every vertex colour equals `species_colour` of that particle; zero particles gives empty buffers.
- `zoom_scale`: positive scroll shrinks the scale and negative grows it; the result stays within the clamp for huge inputs; zero scroll is the identity.
- `pan_offset`: a drag right moves the camera left; a drag down (screen +y) moves the camera up; it scales with `world_per_pixel`.
- `format_title` contains the seed and the particle count.
- `parse_seed`: `None` and `"abc"` give 1; `"42"` gives 42.

**Headless `App`**

Setup: `MinimalPlugins` plus `init_resource::<ButtonInput<KeyCode>>()` plus `SimPlugin` with about 50 particles. All expected values below were observed in the prototype.

- With `TimeUpdateStrategy::FixedTimesteps(1)`: `step_count()` is 0 after the first update, then rises by exactly 1 per update.
- Frame-rate independence: after one update, set `ManualDuration(timestep / 2)`. 120 updates give 59 or 60 steps (59 observed, from nanosecond rounding).
- Spiral cap: with `ManualDuration(1 s)`, every update adds exactly 2 steps.
- Time setup: after one update, `Time<Virtual>::max_delta()` equals `2 * Time<Fixed>::timestep()`.
- Restart: press `KeyCode::KeyR` on the resource and update; `seed` is old + 1 and `step_count()` is 0.
- Render: also insert `Assets::<Mesh>::default()` and `Assets::<ColorMaterial>::default()` as plain resources and add `RenderPlugin`. After two updates the `ParticleMesh` asset has `particles * 8` vertices and `particles * 18` indices.

**Gates**

- `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` all pass.
- `cargo test -p gameofme-sim` passes with its test count unchanged.
- No file under `crates/sim` is modified. Nothing is committed yet, so this cannot be shown with a diff; see open question 1.

No headless behaviour metrics apply. This milestone does not change behaviour, and the metrics runner is milestone 4.

### 3.2 Human checklist

The verifier hands this to a person verbatim. Run `cargo run -p gameofme`; the first build takes minutes.

1. A window opens. Within a second the title reads like `gameofme | seed 1 | 1000 particles | 60 fps | 60 steps/s`.
2. There is a black 16:9 rectangle centred on a dark grey background, with a thin grey margin on all sides. All dots are inside it; a dot on the edge may overhang by its own radius.
3. The dots are round, all the same size, in six colours: red, yellow, green, cyan, blue, magenta. None is white, black or flickering.
4. At the start the dots are scattered evenly and at rest. Within about 10 seconds they organise into clumps, strands or groups chasing each other. They are not frozen, not vibrating in place, and not streaking across the screen.
5. Wrapping: follow a dot or group that reaches an edge. It reappears at the opposite edge at the same height (or same horizontal position for top and bottom). A cluster that straddles an edge continues on the opposite side.
6. Watch the title for a minute. `steps/s` stays between 58 and 62, and `fps` stays near your display's refresh rate without dropping. On a 120 Hz display, expect about 120 fps and still 60 steps/s; that pair is the proof the step rate is independent of the frame rate.
7. Hold the left mouse button and drag. The world follows the cursor like a sheet of paper, in both axes, with no drift when the mouse stops.
8. Scroll. One direction zooms in and the other out, about the centre of the view. It stops at a closest and a furthest zoom without flipping or vanishing. Note whether the speed feels usable on your device.
9. Press `F`. The view returns to the starting framing.
10. Resize the window to tall-and-narrow and to wide-and-short. The whole black rectangle stays visible and centred.
11. Press `R`. The dots reset to a new even scatter, the title shows `seed 2`, and after 10 seconds the behaviour differs from seed 1. Press `R` a few more times; each seed looks different.
12. Quit, then run `cargo run -p gameofme -- 3`. The title shows `seed 3`, and the pattern is the same kind you saw for seed 3 in step 11.
13. Report for each failed item: the seed from the title, the fps and steps/s, and one sentence on what you saw.

---

## 4. Implementation tasks, in order

The tasks are sequential. Each wires its own plugin into `main.rs`, because unused items in a binary crate fail clippy's `-D warnings`. Every task ends with `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` passing, and with no file under `crates/sim` touched.

1. **Simulation resource and fixed step.**
   - Add the `gameofme-sim` path dependency.
   - Create `simulation.rs` with `SimConfig`, `build_simulation`, `SimState`, `SimPlugin` (`configure_time`, `step_simulation`, `restart_on_key`).
   - Add `SimPlugin` to `main.rs` with seed 1.
   - Done when: the `build_simulation` tests and the first five headless tests of 3.1 pass (all except the render test), and the app still opens its window.

2. **Particle rendering.**
   - Create `render.rs` with `species_colour`, `ParticleGeometry`, `particle_geometry`, `ParticleMesh`, `RenderPlugin` (backdrop and mesh).
   - Add the plugin and `ClearColor` to `main.rs`.
   - Done when: the palette and geometry tests and the headless render test pass, and `cargo run -p gameofme` runs 10 seconds with no panic and no error-level log line.

3. **Camera.**
   - Create `camera.rs` with `zoom_scale`, `pan_offset`, `CameraPlugin`.
   - Remove the old `setup` from `main.rs`.
   - Done when: the pure-function tests pass, and exactly one `Camera2d` is spawned (a headless test can count it, or state it by inspection).

4. **Title and seed argument.**
   - Create `hud.rs` with `format_title` and `HudPlugin`.
   - Add `parse_seed` to `main.rs` and wire it.
   - Done when: their tests pass, and `cargo run -p gameofme -- 42` runs without panic.

5. **Docs.**
   - Update "Current state" and "Commands" in `/Users/maximpodkolzin/dev/rust/gameofme/CLAUDE.md`: the app's modules, the seed argument, the keys `R` and `F`, drag and scroll.
   - Save this design as `docs/design/02-rendering.md`.
   - Done when: both files match what was built.

6. **Verification.**
   - The verifier runs the gates in 3.1 and tries to break the headless tests: zero particles, one particle, 256 colours through `particle_geometry` and `species_colour`.
   - It then issues the checklist in 3.2 to a person.
   - Done when: the person has reported on every item. Only then does `BACKLOG.md` mark milestone 2 `done`.

The project skill that launches the app (the milestone's harness feature) is the orchestrator's to add; it is not part of this design.

---

## 5. Open questions for the user

1. **Commit before implementation starts?** Nothing is committed, so nobody can show by diff that `crates/sim` was left alone. Default: make an initial commit first.
2. **World size and density.** 1600x900 with 1,000 particles is my judgment from the radii, not something seen. Default: keep it, and adjust after the first look. Both are fields of `SimConfig`.
3. **Dot shape and size.** Octagons of radius 4 world units, about 6 logical pixels across at the starting zoom. Default: keep.
4. **Restart seed sequence.** `R` gives seed + 1, so seeds are small and easy to report. The alternative is a fresh random-looking seed each time. Default: + 1.
5. **Scroll direction and sensitivity.** I cannot feel them. Default: accept whatever checklist item 8 reports as usable, and tune the two constants in `zoom_scale` if not.
6. **Pause key.** It would be one line (`Time<Virtual>::pause`) and would help when inspecting a pattern. Default: wait for milestone 6.
7. **Cross-seam drawing.** Dots and clusters at the edge are not repeated on the opposite side. Default: leave it out unless it bothers you while watching.

---

## 6. Working answers to the open questions

Set by the orchestrator so implementation can start; the user may overturn any of them.

1. No commit is made, because the user has not asked for one. Instead, sha256 checksums of
   every file under `crates/sim` were recorded before implementation and are compared after.
2. to 7. The architect's defaults stand: 1600x900 with 1,000 particles, octagons of radius 4,
   `R` gives seed + 1, scroll constants tuned after the first look, no pause key yet, no
   cross-seam drawing.

Task 5 (docs) and the launch skill are the orchestrator's. Tasks 1 to 4 are the implementer's.

