# Milestone 10: Cellular Potts in Bevy (design, 2026-12-27)

**Goal:** a native Bevy window that shows the accepted cells, with the web page's controls, the present app's camera, and a readout.

**Shape:** the prototype crate becomes `crates/potts`. A second program, `gameofme-potts`, is added to the `crates/app` package. The two windows share the camera and nothing else.

Labels: **[tested]** I built and ran it in a scratch copy of the repository, since deleted. **[source]** I read it in Bevy 0.20.1 or std. **[inferred]** Neither.

## 1. Where it lives

| Topic | Decision | Reason |
|---|---|---|
| Model | Move `prototypes/cellular-potts` to `crates/potts`, a root workspace member; delete its own `Cargo.lock` and `[workspace]` | Root tests, clippy and both hooks then cover it |
| Window | Second program in the `gameofme` package: `crates/app/src/bin/gameofme-potts/` | One Bevy dependency, and the present wasm gate covers both programs |
| `measure`, `sheet` | Become `crates/potts/examples/potts.rs`, with `png` as a dev-dependency | Only `rules` and `runner` may have third-party dependencies, so the library must have none |
| Web page, hash checks | Kept, moved with the crate | The only proof so far that native and WebAssembly states agree. Retire the page when the Bevy app runs in a browser |

**Rejected:**
- **An engine choice inside the present window.** Its plugins, panel and tests all read `SimState`, so this means large churn. It stays possible later.
- **A second app crate.** It could not use the camera without a third, shared crate.
- **Leaving the prototype in place, used by path.** Hooks and root tests would keep missing it.

**Web exports become opt-in.** `web.rs` exports unmangled functions such as `start` and `step`, which should not end up in the app's wasm file. Put the module behind a feature, `web-page`, and make the library a plain `rlib`. The page is then built with the following command **[tested: all four hashes match in Node]**:

```bash
cargo rustc --release -p gameofme-potts --lib --features web-page --crate-type cdylib --target wasm32-unknown-unknown
```

The wasm file lands in the root `target/`. **Changed after review (2026-12-27):** the first version
served the repository root, which exposed `.git/` and everything else to local processes. The page and
the wasm file are now copied into the git-ignored `crates/potts/out/web/`, and only that directory is
served, on 127.0.0.1. The commands are in `crates/potts/README.md`.

## 2. Keeping milestone 9 safe

**Allowed Cargo edits, and no others:**
- Root `Cargo.toml`: add the member `crates/potts`, and `[profile.dev.package.gameofme-potts] opt-level = 3`. Without the second, workspace members build at level 1.
- `crates/app/Cargo.toml`: `default-run = "gameofme"`, `[lib] name = "gameofme_app"`, and the path dependency on `gameofme-potts`.
- Root `Cargo.lock`: one new `gameofme-potts` package that lists `png`, and one line under `gameofme`. `png` 0.18.1 is already locked, so no version moves.

Never run `cargo update`, and do not touch the release profile or existing profile entries. Commit `Cargo.lock` with the manifests: the night script builds with `--locked` and fails on a stale one.

**[tested]** With these edits `gameofme-evolve` was byte-identical, even after a forced rebuild of our crates, and the runner's dependency and feature tree was unchanged. Its fingerprint before the edits was `9d338abed41c44a9`.

**Proof, run before and after each task that edits a Cargo file.** `$OUT` is a new directory outside the repository:

```bash
cargo build --release --locked -p gameofme-runner
shasum target/release/gameofme-evolve            # same before and after
target/release/gameofme-evolve start $OUT/fp --seed 2 --generations 1 --population 1
grep build_fingerprint $OUT/fp/manifest.json     # 9d338abed41c44a9; about 9 s
git diff --stat HEAD -- crates/sim crates/rules crates/runner rules   # empty
```

This needs no copy of `trial` and writes nothing to `evolution-runs/`. Never run `holdout`.

## 3. What is shared

Only `camera.rs`, moved into a small library, `crates/app/src/lib.rs`. It needs one fact, the world's size, which becomes a resource:

```rust
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct WorldSize(pub Vec2);
```

- `SimPlugin` inserts it for the particle app. The Potts program inserts its own and changes it when the grid changes.
- New behaviour: when `WorldSize` changes after start-up, the camera refits as `F` does. The particle world never changes, so its view does not either.
- In `camera.rs`, two test set-ups insert `WorldSize` instead of building `SimPlugin`. No assertion changes. **[tested, without the refit: all 299 other app unit tests pass unedited]**

**No shared engine trait yet.** The two engines share little beyond "step" and "restart". Extract a trait when the runner has to score Potts.

**Accepted duplication:** the few lines that measure a rate. `hud.rs` is tied to `SimState`, and generalising it would cost more than it saves.

## 4. The Potts program

```rust
// state.rs
pub struct Start { pub seed: u64, pub cells: usize, pub act: bool }  // default: 1, 1, true
pub fn build(start: &Start) -> Result<Potts, PottsError>;            // the only place that picks parameters
#[derive(Resource)]
pub struct PottsState { pub potts: Potts, pub start: Start, pub speed: usize,
                        pub paused: bool, pub generation: u64 }
impl PottsState { pub fn restart(&mut self, start: Start) -> Result<(), PottsError>; } // on Err, unchanged
// picture.rs
pub fn picture_image(potts: &Potts) -> Image;
pub fn write_rgba(rgb: &[u8], rgba: &mut [u8]);
// readout.rs
pub fn readout_text(readout: &Readout) -> String;                    // pure
// main.rs
pub fn parse_args(args: &[String]) -> Result<Args, String>;
pub fn add_potts(app: &mut App, start: Start);                       // no window or GPU plugin
```

**Keys,** the same as the present app wherever both have the action:

| Key | Action |
|---|---|
| `Space` | Pause or resume |
| `.` | Pause if running, then take one step (as the page does) |
| `R` / `Shift+R` | Restart with the next / same seed |
| `C` / `A` | Switch 1 or 50 cells / Act on or off; restart with the same seed |
| `=` / `-` | Faster / slower; the run goes on |
| `H`, `F`, drag, scroll | Readout, reset view, pan, zoom |

A restart keeps the pause state and the speed.

**Readout,** on screen at the top left: seed, step, measured steps per second, frames per second, cells, Act, chosen speed, "paused", and the keys. A browser has no window title bar of its own, so the title stays fixed.

**Arguments:** `[SEED] [--cells 1|50] [--no-act] [--help]`. The `Host` trait is not used: its other methods load and save particle rules. Only `main` reads `std::env::args_os`, which is empty in a browser **[source]**, so a page gets the defaults.

## 5. Drawing

`gameofme_potts::render` stays the only definition of the look. The app adds an opaque alpha byte per pixel, as the page does, and shows the result as one sprite.

- **Format:** `Rgba8UnormSrgb`. The page's bytes are sRGB, the sprite's tint is white, and `Camera2d` defaults to linear tone mapping with dither off **[source]**. The colours should therefore match the page **[inferred; the user checks]**.
- **Sampling:** `ImageSampler::nearest()` on this image only.
- **Usage:** `RenderAssetUsages::default()`, which keeps a copy on the CPU. With `RENDER_WORLD` alone, Bevy takes the bytes away at each upload **[source]**.
- **Update:** redraw only when `(generation, step_count)` differs from what is shown. In Bevy 0.20 `Assets::get_mut` marks an image modified only when it is written through **[source]**. A paused window made no change event **[tested]**.
- **Upload:** 256 KiB for 50 cells, written into the existing texture when its size is unchanged **[source]**. Drawing costs about 1.1 ms for 50 cells and 0.2 ms for one, once per frame **[tested, dev build]**.
- **Restart:** make a new image and set the sprite's `image`, `custom_size` and position together, so a 200 to 256 change leaves no stale bounds.
- **Orientation:** row 0 is at the top, as on the page. One site is one world unit.
- **Edges:** a cell that crosses an edge appears cut, on both sides, as on the page. The surround is the page's darker `#07080c`, so the edge shows.

**One difference from the page:** the page scales by whole pixels. This camera fits the window (about 5.4 to 6.9 screen pixels per site on a 2x display), so neighbouring sites can differ by one pixel.

**Room for smoother drawing:** it replaces `picture.rs` alone, for example with a material that reads ids from a texture.

## 6. Stepping

- One `Potts::step` per `FixedUpdate`, skipped while paused, as in the present app.
- **The pace is fixed in steps per second,** whatever the display rate. Speeds are 60, 120, 240, 480, 960 and 1920, which are the page's six at 60 Hz. The start is 120.
- **Cap:** virtual time advances at most 1/30 s per frame, so at most 64 steps at the top speed **[tested]**, plus a small one-off carry-over when the speed changes. A slower machine runs in slow motion and does not freeze.
- **Cost:** about 0.8 ms per step for 50 cells in a dev build with the profile entry **[tested]**. At 120 steps per second that is about a tenth of one core. 50 cells cannot sustain 1920; expect about 25 frames per second there **[inferred]**.

**Rejected:** the page's 12 ms time budget. It makes the number of steps depend on the clock, which makes tests flaky.

## 7. Tests (no window)

All are fast, using `MinimalPlugins`, `AssetPlugin`, `init_asset::<Image>()` and `TimeUpdateStrategy::ManualDuration`, as the app's tests do now.

- **Same model:** N app steps give the `state_hash` of N direct steps, and a restart repeats it.
- **Pace:** one simulated second gives 120 steps (within 1) at 60 and at 120 frames per second; a long frame obeys the cap; a pause leaves no burst.
- **Keys:** every key, including `.` while running and while paused.
- **Picture:** the image equals `render` plus alpha; its format and sampler; no change event while paused; the right size after `C`.
- **Camera:** refits on `C`, not on `R`.
- **Text and arguments:** readout, help and errors.

**Batch only:** long runs, and the browser itself.

**For the user, at the window:**
1. Do one cell and 50 cells look like the page, in colour, glow and sharpness?
2. Does the starting pace feel right?
3. Do all the keys work, and does the view refit on `C`?
4. Does the picture stay still when paused, and smooth at 120?
5. Does `cargo run -p gameofme` look as before?

## 8. Tasks

Every task ends with:

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo check -p gameofme --target wasm32-unknown-unknown
```

1. **Promote the crate** with `git mv`, as in section 1. Update paths in its README, page, check script and `.gitignore` (`/out`). Done when its tests pass from the root, `cargo clippy -p gameofme-potts --lib --features web-page --target wasm32-unknown-unknown -- -D warnings` passes, `node crates/potts/web/check.mjs` passes after the build in section 1, `cargo run -q --release -p gameofme-potts --example potts -- measure --cells 1 --seeds 1` passes its gates, and the section 2 proof holds.
2. **Share the camera:** the library, `WorldSize`, the refit and its test, `default-run`. Done when no existing assertion changed, `cargo run -p gameofme -- --help` prints the same text, and the proof holds.
3. **State and stepping:** the program, arguments, `PottsState`, keys, speeds. Done when the model, pace, key and argument tests pass, and the proof holds.
4. **Picture and readout.** Done when their tests pass and the program runs for 20 seconds without an error in its log.
5. **Documents:** `CLAUDE.md` (crate, program, commands, dependency rule), `BACKLOG.md` status and queue, the `run-app` skill. Done when `git grep prototypes/cellular-potts` finds only historical text.

A reviewer reads the diff after tasks 2 and 4. Then the user looks.

## 9. Not blocked, not built

- **Several cell types and an adhesion matrix:** `PottsParams` already holds both as plain data, and `build` is the one place to swap in loaded values. Colour by type is a change to `render` only.
- **Chasing and division:** the app keeps no per-cell state, so cells may be added.
- **Left out:** rule files, live editing, evolution, a shared trait, a Bevy web page.

## 10. Risks

| If | Then |
|---|---|
| The runner's hash or the fingerprint changes | Stop and revert the Cargo edit. Do not start the night run |
| `Cargo.lock` shows any other change | Restore it and rebuild without `cargo update` |
| Colours differ from the page | Check the format and tone mapping; do not adjust `render` |
| Uneven site sizes are visible | Snap the fitted scale to whole pixels, in the Potts program only |
| The pace feels slow | See question 1 |

## 11. Questions for the user

1. **What "steps/s" did the page show when you liked it?** It takes 2 steps per *frame*, and this Mac's built-in screen can run at 120 Hz, so you may have watched about 240. Default: 120, with `=` doubling it.
2. **Should it open with 1 cell or 50?** Default: 1, as on the page.
3. **Keep the web page for now?** Default: yes, until the Bevy version runs in a browser.
