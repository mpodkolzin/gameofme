# Milestone 6 design: interactive controls

Status: built, verified and reviewed; window check by a person on 2026-12-15 ("controls work"; the items of the checklist in section 3.2 were not reported individually). Written 2026-12-15 by the architect; amended the same day (see Amendments).

Goal (from `BACKLOG.md` section 6): edit the interaction matrix and parameters live in the app, randomise, switch between library rule sets, and save the current rule set to a file. **Done when** a rule set tuned by hand in the app can be saved and then scored by `gameofme-run`.

## Amendments

**2026-12-15, browser requirement.** The user now requires that the app can later be hosted in a web browser (Bevy compiled to WebAssembly), and has decided that milestone 6 stays native: controls first, web plumbing in a later milestone. This amendment therefore does two things.

- It changes milestone 6 only where a later web build would otherwise force a rewrite, and only where the change costs almost nothing now:
  - one platform seam, the `Host` trait (new section 1.14, decision 2.12), with the native implementation and a test fake;
  - `apply_action` takes the host, and `Controls` no longer holds a path (1.6);
  - saving and the library go through the host (1.8, 1.9), and `crates/rules` gains the pure `render_numbered` (1.8);
  - start-up collects one status string, and the choice between "fatal" and "shown" lives in `main` alone (1.11);
  - the determinism claim is worded per target (2.3);
  - `cargo check -p gameofme --target wasm32-unknown-unknown` is a gate on every task (3.1).
- It records everything worked out for the web build in section 6, "Deferred: web build (a later milestone)", as notes and a task outline. None of it is a milestone 6 task.

Everything else is as first written: the keyboard-and-panel UI, the `Action` layer, `edit.rs`, the write contract, pause and step, the leftovers, and the window checklist.

Milestone 6 adds no dependency, no web tool, no `index.html` and no workflow.

**2026-12-15, as built.** Tasks 1 to 6 of section 4 are in the code. The sections below are the design as written and were not rewritten; where the code departs from them, this list is right and the text is not. Only the window checklist (3.2) was corrected in place. Each item was read in the code.

Controls and editing (1.5, 1.6, 2.5):

- **The rule seed follows the app's seed while nothing is pinned.** 2.5 has it count from the launch seed. As built, `apply_action` first sets `rule_seed` and the origin to the current seed whenever no rules are pinned. So after an unpinned `R` from seed 7 to seed 8, a save is named `random-8-...`, and the first `N` draws rule seed 9, not the matrix already on screen. Once rules are pinned the number no longer follows `R`.
- **A nudge at a limit is a no-op.** Nothing is pinned, `(edited)` is not set, and the status reads `<what> stays at <value>`, for example `r_peak stays at 75.0`.
- **`library_index` starts empty** even when `--rules` names a library file, so the first `]` goes to the first entry and the first `[` to the last.
- **`Controls` has two more fields:** `rule_seed` (the seed of the last random draw; `Origin::Named` has nowhere to keep it) and `parked` (the place `Tab` returns to in the other half of the panel).
- **"Down" on a loaded value too large for a grid step** (one grid step is smaller than the gap between neighbouring `f32` values, or the value does not fit in thousandths) jumps straight to the row's fixed cap. Otherwise it could never be lowered. "Up" leaves such a value where it is, as 1.5 says.
- Status lines the text does not spell out: a nudge gives `<what> = <value>`, a library switch `library: <name> (<i> of <n>)`, randomise `random weights, rule seed <N>`, an empty library `the library is empty`.

Start-up (1.11):

- **`AppSetup` has `warnings`**, one line per library file that did not load. No logger exists while `setup_from_args` runs, so a `Startup` system of `ControlsPlugin` logs them with `warn!`.
- **`--help` wins over other argument mistakes** on the line (`--help --bogus` is help, exit 0), and nothing is loaded when help is asked for. `AppArgs` carries a `help` field for it. The argument straight after `--rules` is always its value. A non-UTF-8 argument is still an error even beside `--help`, because the host reads the arguments before they are parsed.

The panel (1.10, 2.10):

- **The matrix window above 8 colours is derived from the cursor, not scrolled:** `panel_model` is pure and keeps no scroll position, so the window starts three before the cursor's index, kept inside the matrix.
- A weight of exactly zero is dim, not green or red.
- A parameter row is one span, so the highlight covers the name and the value.
- Lines do not wrap (`LineBreak::NoWrap`). The font is 14 px. The selected span is black on near-white. The status line is in the error colour only when it starts with `error:` or `save failed:`.
- About 104 spans at six colours, not about 70 (2.10). The verifier measured `panel_model` in release at 0.0099 ms for 6 colours and 0.0144 ms for 256, under the 0.1 ms bar.
- The first line separates its parts with five spaces, as the layout in 1.10 shows; checklist item 1 had two.

Saving (1.8):

- `render_numbered` compares the read-back file by `f32` bits, which is stricter than `==` (it tells `-0.0` from `0.0`); a mismatch is `InvalidData`.
- All 999 names taken is an `AlreadyExists` error.

After verification, a fix round took three findings. All three changes were in the code when this entry was written; the fix round's own tests had not been rerun by the writer of this entry.

- **Fixed after verification: the displayed rule-set name is ASCII and bounded.** The panel's first line and the library status show a name through `controls::display_name`: every character outside printable ASCII becomes `?`, and a name longer than 40 characters is cut and ends in `...`. The status line as a whole is shown as printable ASCII too. This is display only: the origin, the base of a save and the saved file keep the real name.
- **Fixed after verification: any other key press cancels a pending discard** (1.6 said "any other action"). `R`, `Shift+R`, `Space`, `.`, `F` and keys bound to nothing now cancel it as well, and the warning is cleared from the status line. A modifier key alone and idle frames do not cancel it.
- **Fixed after verification: `save_numbered` skips taken names without rendering.** As 1.8 orders it, the file was rendered and parsed back once per number already taken; the verifier measured about 37 ms per taken number for a 256-colour rule set. Now a name that something already holds (seen with `symlink_metadata`, so a dangling link counts) is passed over before anything is rendered, and `create_new` remains the guard against two programs saving at once.

## 0. Summary

- **UI:** editing is by keyboard. A read-only text panel, drawn with Bevy's built-in UI, shows the matrix, the parameters, the cursor and a status line. No new dependency.
- **Edits are data.** Every key maps to an `Action`; one function applies an action to the app's state. A mouse or egui front end added later would emit the same actions.
- **The core validates, the app proposes.** An edit builds a whole candidate `RuleSet` with `RuleSet::new` and hands it to the simulation. A half-edited value never exists. A rejected candidate leaves the simulation untouched and shows the core's message.
- **`crates/sim` does not change.** `crates/rules` gains two file functions, `load_dir` and `save_numbered`, and one pure function, `render_numbered`.
- **One platform seam.** Everything that differs between a desktop and a browser (start-up input, the `--rules` value, the library source, saving) is behind the `Host` trait in `crates/app/src/host.rs`. Milestone 6 ships `NativeHost` only. Editing, actions and the panel never touch a file, a path or an argument list.
- **Tweaks are live; replacements restart.** Changing one weight or parameter keeps the particles. Switching library entry or randomising rebuilds from the current seed at step 0.
- **Saving** writes `saved-rules/<base>-NNN.toml`, never overwrites, and never writes into `rules/`.
- **Pause and single step** are added now, with a same-seed restart.
- **All five leftovers** from earlier reviews are folded in.

## 1. The design

### 1.1 What the core provides (no additions)

The app uses these existing items of `gameofme-sim`:

- `RuleSet::new(colours, matrix, params) -> Result<RuleSet, SimError>`: validates a whole value.
- `RuleSet::random(colours, params, &mut Rng) -> Result<RuleSet, SimError>`.
- `RuleSet::{colours, matrix, params}`, `Params` (public fields), `Rng::new(seed)`.
- `Simulation::set_rules(RuleSet) -> Result<(), SimError>`: fails only with `ColourOutOfRange`, and then keeps the old rules.
- `Simulation::from_seed`, `step`, `rules`, `particles`, `step_count`.

I considered adding `RuleSet::with_weight` and `with_params` to the core. They are not needed: rebuilding 36 floats per key press costs nothing, and milestone 7 or 9 can add them when a mutation operator actually wants them.

### 1.2 The app's write contract

Today the app makes two kinds of write to the core. This milestone adds a third. The complete list:

| Write | Where it may appear | On error |
|---|---|---|
| `Simulation::step()` | `step_simulation`, and the single-step action | cannot fail |
| Replace the whole `Simulation` | `SimState::restart` and `SimState::replace_rules` only | old simulation kept, message to the status line and `error!` |
| `Simulation::set_rules` | `SimState::tweak_rules` only | old rules kept, message to the status line |

Rules that follow from it:

- The app never holds a parameter or weight the simulation does not have. The rule set in force is `state.sim.rules()`; the panel reads it from there.
- A candidate is built whole, validated by `RuleSet::new`, then swapped. There is no "apply" step and no partly edited state.
- The app computes no force and moves no particle. `edit.rs` decides step sizes and clamps, which is UI policy; whether a value is legal is decided by the core alone.
- Reviewer check: outside tests, `.set_rules(` appears once in `crates/app/src`, and `sim` is assigned only in `simulation.rs`.

### 1.3 Module layout, `/Users/maximpodkolzin/dev/rust/gameofme/crates/app/src/`

| File | Change | Holds | Platform-free? |
|---|---|---|---|
| `main.rs` | reworked | `parse_args` (adds `--help`), `setup_from_args`, `add_game`, `main` | all but `main` |
| `host.rs` | new | `Host` trait, `LibraryFile`, `NativeHost`, `utf8_args`, test-only `MemoryHost` | the trait yes; `NativeHost` is the native side |
| `simulation.rs` | extended | `SimState` (adds `paused`, `generation`), `tweak_rules`, `replace_rules`, `restart`, run-control keys, `SimWrites` set | yes |
| `edit.rs` | new, no Bevy | `Target`, `ParamField`, `Direction`, `Step`, `nudge`, `randomised` | yes |
| `controls.rs` | new | `Controls` resource, `Action`, `actions_from_keys`, `apply_action`, `ControlsPlugin` | yes |
| `panel.rs` | new | `PanelModel`, `panel_model`, `PanelPlugin` | yes |
| `camera.rs` | small fix | `world_per_pixel` | yes |
| `hud.rs` | small fix | restart detected by `generation`, not seed | yes |
| `render.rs` | ordering only | `.after(SimWrites)` | yes |

"Platform-free" means: no `std::fs`, `std::env`, `std::process`, `std::path` and no `cfg(target_arch)` in the file outside its tests. Reviewer check: `grep -n "std::fs\|std::env\|std::process\|PathBuf\|Path::" crates/app/src` finds matches only in `host.rs`, in `main()` itself, and inside `#[cfg(test)]` modules.

### 1.4 `simulation.rs`

```rust
#[derive(Resource)]
pub struct SimState {
    pub sim: Simulation,
    pub seed: u64,
    pub config: SimConfig,
    /// Pinned rules, kept across restarts; `None` draws random rules per seed (unchanged meaning).
    pub rules: Option<RuleSet>,
    /// While true, `FixedUpdate` does not step.
    pub paused: bool,
    /// Goes up by one each time `sim` is replaced.
    pub generation: u64,
}

impl SimState {
    /// Live edit: `sim.set_rules(rules)`, then pins them. The particles and step count stay.
    pub fn tweak_rules(&mut self, rules: RuleSet) -> Result<(), SimError>;
    /// Wholesale replacement: rebuilds from the current seed at step 0 and pins the rules.
    pub fn replace_rules(&mut self, rules: RuleSet) -> Result<(), SimError>;
    /// Rebuilds for `seed` with the pinned rules, or random rules when none are pinned.
    pub fn restart(&mut self, seed: u64) -> Result<(), SimError>;
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SimWrites;
```

- On any `Err` the three methods leave `self` exactly as it was.
- Invariant, tested: when `rules` is `Some`, it equals `sim.rules()`.
- `step_simulation` returns early when `paused`. `FixedUpdate` keeps running, so there is no burst of steps on resume.
- `restart_on_key` stays in this file and handles the run-control keys: `R`, `Shift+R`, `Space`, `.`. It is in the `SimWrites` set. The existing `R` tests stay as they are.
- `render.rs`, `hud.rs` and `panel.rs` order their systems `.after(SimWrites)` instead of `.after(restart_on_key)`.
- `hud.rs` compares `generation` where it compares the seed today. A same-seed rebuild would otherwise produce a wrong step rate for one interval. The title format does not change.

### 1.5 `edit.rs` (pure, no Bevy)

```rust
pub enum ParamField { RRepel, RPeak, RAttract, ForceStrength, Friction, MaxSpeed }
pub enum Target { Weight { subject: usize, other: usize }, Param(ParamField) }
pub enum Direction { Up, Down }
pub enum Step { Coarse, Fine }

/// The rule set with one value moved to the next grid point in `direction`.
pub fn nudge(rules: &RuleSet, target: Target, direction: Direction, step: Step)
    -> Result<RuleSet, SimError>;

/// `RuleSet::random(rules.colours(), *rules.params(), &mut Rng::new(rule_seed))`.
pub fn randomised(rules: &RuleSet, rule_seed: u64) -> Result<RuleSet, SimError>;
```

Grid and limits:

| Value | Coarse | Fine (Shift) | Lower | Upper |
|---|---|---|---|---|
| weight | 0.1 | 0.01 | -1 | 1 |
| `r_repel` | 5 | 1 | 0 | `r_peak` |
| `r_peak` | 5 | 1 | `r_repel` | `r_attract` |
| `r_attract` | 5 | 1 | `r_peak` | 300 |
| `force_strength` | 10 | 1 | 0 | 1000 |
| `friction` | 0.5 | 0.1 | 0 | 10 |
| `max_speed` | 50 | 10 | 0 | 2000 |

How a nudge is computed:

- Work in whole thousandths as `i64`, from `(value as f64 * 1000.0).round()`. Up goes to the next multiple of the step strictly above; down to the next strictly below. Convert back with `(units as f64 / 1000.0) as f32`.
- Then clamp so an edit never moves a value further out of range: up is `candidate.min(upper).max(value)`, down is `candidate.max(lower).min(value)`.
- A value off the grid (a random weight such as 0.4375, or `friction = 0.15`) therefore lands on the grid at the first press. A value loaded above an upper limit stays where it is on "up" and comes down on "down".
- Radii clamp against their neighbours, so `r_repel <= r_peak <= r_attract` holds after every press. To widen `r_peak` past `r_attract`, raise `r_attract` first.
- The result goes through `RuleSet::new`. The function returns its `Result` unchanged; the clamps make `Err` unexpected, not impossible to handle.

Why integers: adding `0.1_f32` repeatedly gives values like `0.70000005`, which `to_toml` would faithfully write into the saved file. On the grid, a saved file reads `0.7`.

The arithmetic here is `+`, `*`, `/`, `round` and casts on IEEE values, with no library maths, so a nudge gives the same value on every target.

### 1.6 `controls.rs`

```rust
pub enum Origin {
    /// Random weights from `Rng::new(rule_seed)`.
    Random { rule_seed: u64 },
    /// A named rule set: a library entry or the `--rules` value. `name` is what the host called it.
    Named { name: String },
}

pub struct LibraryEntry { pub name: String, pub rules: RuleSet }

#[derive(Resource)]
pub struct Controls {
    pub origin: Origin,
    pub edited: bool,
    pub cursor: Target,
    pub library: Vec<LibraryEntry>,
    pub library_index: Option<usize>,
    /// The rules last saved and the label the host gave the save (natively, the path).
    pub last_saved: Option<(RuleSet, String)>,
    pub status: String,
    pub panel_visible: bool,
    /// A discarding action waiting for its second press.
    pub pending_discard: Option<Action>,
}

pub enum Action {
    MoveCursor { dx: i32, dy: i32 }, ToggleFocus,
    Nudge(Direction, Step),
    Randomise, Library(i32), Save, TogglePanel,
}

pub fn actions_from_keys(keys: &ButtonInput<KeyCode>) -> Vec<Action>;
pub fn apply_action(state: &mut SimState, controls: &mut Controls, host: &dyn Host, action: Action);
```

- `handle_keys` (in `Update`, in `SimWrites`) is three lines: read keys, map, apply. It takes `Res<HostRes>` and passes `&*host.0`. Tests call `apply_action` directly for most cases and press keys for a few.
- `apply_action` does no IO itself. `Action::Save` is the only action that calls the host.
- Changed by the amendment: `Controls` has no `save_dir` (the directory belongs to `NativeHost`), and `last_saved` holds a display label, not a `PathBuf`.

Behaviour of each action:

- **MoveCursor / ToggleFocus.** Arrows move inside the matrix, clamped at the edges, or up and down the six parameters. `Tab` switches between the two. A rule-set replacement with a smaller colour count clamps the cursor into range.
- **Nudge.** `edit::nudge` on `state.sim.rules()`, then `state.tweak_rules`. Sets `edited`. On `Err` the status line shows the `SimError` text and nothing else changes.
- **Randomise.** `rule_seed` goes up by one (`wrapping_add`); `edit::randomised`; `state.replace_rules`. Origin becomes `Random { rule_seed }`, `edited` false.
- **Library(±1).** Moves `library_index` with wrap-around (from `None`, `+1` goes to the first entry and `-1` to the last); `state.replace_rules(entry.rules.clone())`. Origin becomes `Named`, `edited` false. With an empty library the status says so.
- **Unsaved edits guard.** When `edited` is true and the current rules are not the ones last saved, the first press of Randomise or Library only sets the status to `unsaved edits: S saves, the same key again discards`. The same action again goes through. Any other action clears the pending state.
- **Save.** Section 1.8.
- **TogglePanel.** Hides or shows the panel.

### 1.7 Key bindings

| Key | Effect |
|---|---|
| Arrows | Move the cursor |
| `Tab` | Switch the cursor between the matrix and the parameters |
| `=` / `-` | Raise / lower the selected value by the coarse step |
| `Shift` with `=` / `-` | The fine step |
| `N` | New random weights (current colour count and parameters), restart at this seed |
| `]` / `[` | Next / previous library entry, restart at this seed |
| `S` | Save the current rule set |
| `Space` | Pause / resume |
| `.` | One step, while paused |
| `R` | Restart with the next seed (as today) |
| `Shift+R` | Restart with the same seed |
| `H` | Hide / show the panel |
| `F`, drag, scroll | Camera, unchanged |

There is no key repeat: holding `=` changes the value once. Twenty coarse presses cross the whole weight range.

No binding uses `Ctrl`, `Cmd`, `Alt` or a function key. That was true of the first design and is now a rule, because those are the keys a browser keeps for itself (section 6.5).

### 1.8 Saving

In `crates/rules/src/lib.rs`:

```rust
/// Every `*.toml` regular file in `dir` whose name does not start with a dot, sorted by file
/// name, each with the result of `load`. `Err` only when the directory cannot be listed.
pub fn load_dir(dir: &Path) -> io::Result<Vec<(PathBuf, Result<RuleFile, RuleFileError>)>>;

/// The file name `<base>-NNN.toml` and the TOML text of a rule file named `<base>-NNN`.
/// Pure: touches no file. `InvalidInput` for a bad `base` or a `number` outside 1 to 999;
/// an error, too, if the text does not parse back to the same file.
pub fn render_numbered(base: &str, number: u32, description: &str, rules: &RuleSet)
    -> io::Result<(String, String)>;

/// Writes `rules` to the first free `dir/<base>-NNN.toml`, NNN from 001 to 999, and returns
/// the path. The file's `name` is its stem. Never overwrites.
pub fn save_numbered(dir: &Path, base: &str, description: &str, rules: &RuleSet)
    -> io::Result<PathBuf>;
```

`render_numbered`, in order:

1. Rejects a `base` that is empty or has a character outside `a-z`, `0-9` and `-`.
2. Builds the `RuleFile` with `name = "<base>-NNN"`, renders it with `to_toml`, and checks `parse(&text) == file`. A mismatch is an error. This is the "without loss" guarantee, and it holds before anything is written anywhere.

`save_numbered`, in order:

1. `render_numbered(base, 1, ..)` once, so a bad base fails before the directory is created.
2. `create_dir_all(dir)`.
3. For each number: `render_numbered`, then open with `OpenOptions::new().write(true).create_new(true)`. `AlreadyExists` moves to the next number. `create_new` is atomic, so two apps saving at once cannot overwrite each other.
4. Writes. If the write fails, removes the file it created and returns the error.
5. All 999 taken is an error.

Why these live in `crates/rules` and not in the app: they are handling of rule files with no engine in them, their tests run without building Bevy, and milestone 9 has to save its best rule sets too. Why `render_numbered` is separate: it is the part of saving that has nothing to do with a disk. `save_numbered` needs it anyway; splitting it out costs one function boundary, and a browser download later reuses it unchanged (section 6.3).

In the app, `Action::Save`:

- **Trigger:** `S`.
- **Base name:** the origin. `Named { name }` gives the name with every character outside `a-z0-9-` replaced by `-` after lower-casing (empty becomes `rules`); `Random { rule_seed }` gives `random-<rule_seed>`.
- **Description:** generated, one sentence, no clock and no user data. For example: `Saved from the gameofme app. Started from herds, then edited by hand. App seed 7.` There is no text entry in the app; edit the file to say more.
- **The write:** `host.save(&base, &description, state.sim.rules())`, which returns a label for the status line. `NativeHost` calls `save_numbered(&self.save_dir, ..)` and returns the path as text.
- **Destination (native):** `saved-rules/`, relative to the working directory. Not `rules/`: that directory is the curated library, and its test rejects any file without a row in `TARGETS`. Moving a saved file into the library is a deliberate act with a metric box, the rule-designer's job. Examples: `saved-rules/herds-001.toml`, `saved-rules/random-7-002.toml`.
- **Repeat presses:** if the current rules equal the ones last saved, the host is not called and the status reads `already saved as <label>`.
- **Feedback:** status line `saved <label>`, and one `info!` line with the label.
- **Failure:** status line `save failed: <error>`, one `error!` line, the simulation carries on. Natively no partial file is left.

### 1.9 The library in the app

- At start-up, `setup_from_args` calls `host.library()`. `NativeHost` answers with `gameofme_rules::load_dir(&self.library_dir)`, where `library_dir` is `rules`.
- Every file that loads becomes a `LibraryEntry` named by the host (natively, the file stem), in the host's order (natively, file-name order). `sample.toml` is included: it is a valid rule file and the only three-colour one, which makes it the test of a colour-count change.
- A file that fails to load is skipped with one `warn!` line. The start-up status reads, for example, `library: 10 entries, 1 skipped`. This is deliberately not fatal, unlike a bad `--rules` file, which the user named.
- When the host cannot produce a library at all (natively, a missing or unreadable directory), the library is empty and the status reads `no library: <the host's message>`, natively `no library: rules/ not found`. Run the app from the repository root.
- The library is read once. Files saved during the session do not join the list; reopen one with `--rules`.
- **Colour count.** Switching entries always rebuilds the simulation with `Simulation::from_seed`, so the particles are respawned with the new rule set's colour count. `set_rules` is never asked to change the count. The renderer already takes the count from `sim.rules().colours()`.

### 1.10 `panel.rs`

One UI entity holds `Text`, a `Node` (absolute, top-left, 8 px in, 6 px padding) and a translucent black `BackgroundColor`. Its content is a list of `TextSpan` children, so each piece can have its own colour. The default font is Bevy's embedded FiraMono subset, which is monospaced, so columns line up. Only ASCII is used.

```rust
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PanelModel { pub spans: Vec<PanelSpan> }
#[derive(Debug, Clone, PartialEq)]
pub struct PanelSpan { pub text: String, pub style: SpanStyle, pub selected: bool }
pub enum SpanStyle { Plain, Dim, Species(u8), Positive, Negative, Error }

pub fn panel_model(state: &SimState, controls: &Controls) -> PanelModel;
```

Layout, for six colours with the cursor on row 0, column 1:

```
rules: herds (edited)     seed 7     PAUSED at step 1234
        0      1      2      3      4      5
 0   +0.15  +0.90  +0.00  +0.00  +0.00  +0.00
 1   +0.00  +0.15  +0.90  +0.00  +0.00  +0.00
 ...
 5   +0.90  +0.00  +0.00  +0.00  +0.00  +0.15
selected: force on colour 0 from colour 1 = 0.9
   r_repel          25
   r_peak           30
   r_attract        85
   force_strength   66
   friction         1.6
   max_speed        200
saved saved-rules/herds-001.toml
arrows move | Tab matrix/params | -/= change (Shift fine) | N random | [ ] library
S save | Space pause | . step | R next seed | Shift+R same seed | F view | H hide
```

- Row and column numbers are drawn in the species colour (`render::species_colour`), so the reader can tell which colour row 2 is.
- Weights are shown as `{:+.2}`, green when positive and red when negative. The display rounds; the `selected:` line shows the exact value with `{:?}`, and states the orientation in words.
- The selected cell or parameter has `selected: true`, drawn with a `TextBackgroundColor`. The `selected:` line is the fallback if the highlight does not draw.
- The first line reads `rules: random per seed` while nothing is pinned, `random 8` after `N`, the name for a file, with `(edited)` added after any nudge.
- The step count appears only while paused. A running step count would change the model every frame.
- **More than 8 colours:** the matrix shows an 8 by 8 window that scrolls to keep the cursor in view; the headers carry the real indices. A 256-colour file therefore costs the same as a 6-colour one.

`update_panel` runs in `Update` after `SimWrites`. It builds the model, compares it with the previous one kept in a `Local`, and only when they differ despawns the span children and spawns new ones. `H` sets the root's `Visibility`.

The mouse is not involved. Dragging over the panel still pans the camera.

The two key lines at the bottom are the app's key reference on every platform; `--help` prints the same table (1.11).

### 1.11 `main.rs`

```rust
pub struct AppSetup {
    pub seed: u64,
    pub config: SimConfig,
    /// The `--rules` value: its rule set and the name the host gave it.
    pub rules: Option<(RuleSet, String)>,
    pub library: Vec<LibraryEntry>,
    /// The first status line: the library report, for example `library: 10 entries`.
    pub status: String,
}
pub enum Launch { Run(AppSetup), Help }

/// `[SEED] [--rules VALUE]`, `--help`, `-h`. Pure. `rules` is a `String`, not a path.
pub fn parse_args(args: &[String]) -> Result<AppArgs, String>;
/// Reads the host's arguments, resolves `--rules` and the library through the host.
pub fn setup_from_args(host: &dyn Host) -> Result<Launch, String>;
/// The usage line and the key table of 1.7.
pub fn help_text() -> String;
/// Adds the clear colour, `HostRes` and the six game plugins. No window or GPU plugin.
pub fn add_game(app: &mut App, setup: AppSetup, host: Box<dyn Host>);
```

- `AppArgs.rules` changes from `Option<PathBuf>` to `Option<String>`: what the value means is the host's business. The existing `parse_args` tests change only in the helper that builds the expected value.
- `setup_from_args` calls `host.args()`, `parse_args`, `host.load_rules(value)` when `--rules` was given, and `host.library()`. It does not print and does not exit.
- `main` is the only place that decides what an error means on this platform. Natively: on `Help` print `help_text()` to stdout and return 0; on `Err` print `error: ...` to stderr and return 1; otherwise `App::new()`, `DefaultPlugins`, `add_game`, `run`. A later web `main` makes a different choice with the same `Result` (section 6.4); nothing else moves.
- `add_game` takes an `App` and does not create one because `DefaultPlugins` cannot be built in a test (winit needs the main thread). A test adds `MinimalPlugins`, the input and asset resources and a window entity, then calls `add_game` with a `MemoryHost`.
- `SimPlugin`'s fields do not change.
- `--help` and `-h` are accepted anywhere on the line. The two existing tests that expect `unknown flag --help` (`main.rs` line 277 and `crates/app/tests/verifier_cli.rs` line 64) must change with it.
- A non-UTF-8 argument gives `error: argument N is not valid UTF-8 (usage: ...)` and exit code 1. The check is `utf8_args`, which now lives in `host.rs` because `OsString` arguments are a native matter.
- `load_rules(path)` moves from `main.rs` to `host.rs` with its four tests.

### 1.12 `camera.rs`

```rust
/// World units per logical pixel for an `AutoMin` projection at `scale`.
pub fn world_per_pixel(window: Vec2, min: Vec2, scale: f32) -> f32;
```

- It repeats Bevy's `AutoMin` rule: if `window.x * min.y > min.x * window.y` the height is the limit and the result is `min.y / window.y * scale`; otherwise `min.x / window.x * scale`.
- `pan_zoom_camera` uses it with the scale as it stands after this frame's zoom, in place of `ortho.area.width() / window.width()`. For any other scaling mode it falls back to the old expression.
- This removes the app's reliance on `ortho.area`, which Bevy refreshes in `PostUpdate`.

### 1.13 Bevy 0.20.1 items checked

All read in source under `~/.cargo/registry/src/index.crates.io-*/`; none compiled for this design.

- `bevy-0.20.1/Cargo.toml`: the default features are `2d`, `3d`, `ui`, `audio`. `ui` brings `bevy_ui` and `bevy_ui_widgets`; `default_platform` brings `default_font`. The app's `bevy = "0.20"` therefore already has UI text.
- `bevy_text-0.20.1/src/lib.rs` line 86: the default font is `FiraMono-subset.ttf`.
- `bevy_ui-0.20.1/src/widget/text.rs` line 128: `Text(pub String)`, `Text::new`.
- `bevy_text-0.20.1/src/text.rs`: `TextSpan(pub String)` and `TextSpan::new` (line 194), `TextFont { font, font_size: FontSize, .. }` with `From<f32> for FontSize`, `TextColor(pub Color)` (line 1405), `TextBackgroundColor(pub Color)` (line 1429).
- `bevy-0.20.1/examples/ui/text/text.rs` and `text_background_colors.rs`: a `Text` with `Node` on one entity, spans added with `with_child` / `with_children`, per-span colours and background colours in UI text, and a plain `Camera2d` as the UI camera.
- `bevy_ui-0.20.1/src/ui_node.rs`: `Node { position_type, left, top, padding, .. }`, `BackgroundColor(pub Color)`, the `px` helper.
- `bevy_ecs-0.20.1/src/relationship/related_methods.rs` line 535: `EntityCommands::despawn_children`.
- `bevy_input-0.20.1`: `KeyCode::{Equal, Minus, BracketLeft, BracketRight, Period, Space, Tab, ArrowUp, ShiftLeft, ShiftRight, KeyN, KeyS}`; `ButtonInput::{just_pressed, any_pressed}`.
- `bevy_camera-0.20.1/src/projection.rs` lines 696 to 707: the `AutoMin` rule copied in 1.12.
- `#[derive(SystemSet, Debug, Hash, PartialEq, Eq, Clone)]`, as in `examples/ecs/ecs_guide.rs` line 285.

**Not verified by anyone:** that a `TextBackgroundColor` on a UI span draws as a highlight, that `Text` entities spawn without the UI plugins under `MinimalPlugins`, the font size that reads well, and everything on screen. The panel task's implementer checks the first two while building.

**UI crate, checked for the comparison in 2.1:** `bevy_egui` 0.43.2 is on crates.io; its `Cargo.toml` depends on the `bevy_*` 0.20.0 crates and `egui` 0.36, with `rust-version` 1.95 (the local toolchain is 1.100).

Items checked for the web build are listed in section 6.9.

### 1.14 `host.rs`: the platform seam (new)

```rust
/// One library entry as the host found it: a name and what loading it gave.
/// The error is one line, ready for a log.
pub struct LibraryFile { pub name: String, pub file: Result<RuleFile, String> }

/// Everything the app asks of the machine it runs on. Errors are one line, no `error: ` prefix.
pub trait Host: Send + Sync + 'static {
    /// The start-up arguments after the program name, in command-line form.
    fn args(&self) -> Result<Vec<String>, String>;
    /// The rule set a `--rules VALUE` names here, and the name to show for it.
    fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String>;
    /// The rule library, in display order. `Err` when there is no library at all.
    fn library(&self) -> Result<Vec<LibraryFile>, String>;
    /// Keeps `rules` somewhere the user can get at, never replacing an earlier save, and
    /// returns a label for the status line.
    fn save(&self, base: &str, description: &str, rules: &RuleSet) -> Result<String, String>;
}

#[derive(Resource)]
pub struct HostRes(pub Box<dyn Host>);

pub struct NativeHost { pub library_dir: PathBuf, pub save_dir: PathBuf }
impl Default for NativeHost { /* "rules", "saved-rules" */ }

pub fn utf8_args(args: impl Iterator<Item = OsString>) -> Result<Vec<String>, String>;
```

What `NativeHost` does:

| Method | Native behaviour |
|---|---|
| `args` | `utf8_args(std::env::args_os().skip(1))` |
| `load_rules(value)` | `value` is a path: `gameofme_rules::load`, error through `RuleFileError::one_line`; the name is the file stem |
| `library` | `load_dir(&self.library_dir)`; a missing directory is `Err("rules/ not found")` |
| `save` | `save_numbered(&self.save_dir, ..)`; the label is the path as text |

`MemoryHost` (`#[cfg(test)]`, in `host.rs`) is the second implementation milestone 6 ships. It has no files: it holds a list of arguments, a list of `(name, TOML text)` pairs as its library, resolves `load_rules(value)` by library name, and keeps saves in a `Mutex<Vec<(String, String)>>` with a label like `memory:herds-001.toml`, numbering with `render_numbered`. A flag makes its `save` fail. It exists for two reasons: the controls tests need a host that touches no disk, and it is shaped like a browser, so the tests show the trait is enough for one before any web code exists.

What is deliberately **not** in the trait:

- **Error reporting before the window, and quitting.** These are two lines in `main`, which already differs per platform by nature. `setup_from_args` returns a `Result`; nothing below `main` prints to stderr or returns an exit code.
- **The window title.** `hud.rs` is unchanged in this milestone (section 6.6 says what the web will need).
- **Logging.** `info!`, `warn!` and `error!` already go to the right place on both targets.
- **Time and randomness.** The app has neither outside Bevy's `Time` and the core's `Rng`.

## 2. Decisions and rejected alternatives

### 2.1 UI approach

| Option | Cost | Risk against Bevy 0.20 | Testability |
|---|---|---|---|
| A. Keys, state in the window title | smallest | none | full, but a title cannot show a 6x6 matrix |
| **B. Keys, read-only Bevy UI text panel** | two modules; `Text`, `TextSpan`, `Node` only | low: a handful of long-standing components | full: the panel is a pure function to a comparable model, and every change is an `Action` |
| C. Mouse widgets from `bevy_ui_widgets` / feathers | sliders, focus, picking, and a guard so a drag on a slider does not pan the camera | higher: much more API, and younger | logic testable, widget wiring only at the window |
| D. `bevy_egui` 0.43.2 | least code for sliders and a clickable grid | compatible on paper; a new dependency and more compile time | logic testable, widget wiring only at the window |

**Recommendation: B.**

- It needs no decision from the user about a dependency, and nothing the app does not already compile.
- Agents cannot see the window. B is the option where the most behaviour is provable without one: the panel's text is asserted exactly.
- The `Action` layer keeps D open. If typing at a matrix proves tedious, an egui panel replaces `actions_from_keys` and `panel.rs` and leaves `edit.rs`, `controls.rs`' state and all their tests alone.
- B also suits the browser: it uses only what Bevy's default features already compile for wasm. A on the other hand would not work there at all, because the title is not visible on a web page (6.6).

A is rejected because the matrix must be visible to be tuned. C is rejected as the most new API for no testing gain. D is the user's call (open question 1).

### 2.2 Live tweak against restart

- A nudge keeps the particles. Watching a structure respond to one changed weight is the point of tuning by hand.
- A wholesale replacement restarts at the current seed. From that moment the run is a function of the rule set, the seed and the config alone, and is the same run as `cargo run -p gameofme -- SEED --rules FILE`.
- Rejected: applying a library entry or random weights to the running particles when the colour count matches. It would behave differently for `sample.toml` than for the other nine, and no on-screen state would be reproducible.

### 2.3 What "the current rule set" means

- The current rule set is `state.sim.rules()` at the moment `S` is pressed.
- **A saved file reproduces the rules, not the trajectory.** A run that was edited at step 400 and again at step 900 cannot be replayed from the file: the edit times are not recorded, and recording them is milestone 7's subject (rules that change over time).
- To see what the file will do from a clean start, press `Shift+R`. That run matches `--rules <saved file>` with the same seed, bit for bit, **on the same build and the same target**. A headless test asserts it.
- **Amended wording.** The project's determinism promise is "same seed, rule set and step count give the same state for one build on one target". It is not a promise across targets. The core calls `f32::exp` once per step (`crates/sim/src/sim.rs` line 227), and a native build and a wasm build link different implementations of it, which may differ in the last bit; chaotic motion then amplifies the difference. So a rule set saved in a browser and scored natively by `gameofme-run` is scored on the same *rules*, and its metrics are valid, but its particle positions at step N need not equal what the browser drew. Nobody has measured whether they differ (6.8).
- The runner scores the file under its own settings (world, particle count, seeds), as it does for every rule file.

### 2.4 Restart after edits

- `SimState.rules` keeps its meaning. `None`: nothing is pinned, and `R` draws new random rules for the next seed, exactly as today, so the picture for `cargo run -p gameofme -- 3` and the `R` sequence after it do not change.
- The first nudge, library switch or randomise pins the rules. From then on `R` and `Shift+R` keep them and only respawn the particles.
- The panel's first line says which state applies.
- Rejected: `R` always keeping the rules. It is a simpler rule, but it changes the default behaviour a person has confirmed twice, and it breaks "the title's seed identifies the picture" for the unpinned case, because a pinned spawn does not share the generator with the weights (open question 3).

### 2.5 Randomise

- `RuleSet::random(colours, params, &mut Rng::new(rule_seed))` with the core's own generator; the app has no other source of randomness and reads no clock.
- `rule_seed` starts at the launch seed and goes up by one per press, so the sequence is the same every time for the same launch.
- The colour count and the six parameters are kept; only the weights are drawn.
- With six colours and default parameters, `random N` is the matrix that `cargo run -p gameofme -- N` draws.
- The number is in the panel and in the saved file's name, and the rule set can always be saved, so reproducing one never depends on remembering the number.

### 2.6 Parameters without invalid states

Clamping against the neighbouring radius was chosen over pushing the neighbour along. Pushing changes a value the cursor is not on, which is hard to see and to undo. Typing a number was rejected with text entry in general: a typed value passes through invalid states (`2`, `25`, `250`) unless there is a commit step.

### 2.7 Library source (revisited for the browser)

A browser has no directory to scan, and Bevy's HTTP asset reader cannot list one, so the question the first design settled in one paragraph is reopened. The options:

| Option | Native | Web later | Kept equal to `rules/` by |
|---|---|---|---|
| **A. Directory scan behind `Host::library` (this milestone)** | a new file appears on the next launch, no rebuild; depends on the working directory | needs its own source (B or C) | it *is* `rules/` |
| B. Embedded at build time on both targets | no dependence on the working directory; a new or changed file needs a rebuild | works unchanged | a `build.rs` that lists the directory, or a hand-written index plus a test |
| C. HTTP fetch of a manifest | not applicable | asynchronous start-up, a manifest to generate, a loading state for the library | a generated manifest |

**Recommendation for milestone 6: A.**

- On native merits the scan is right. The architecture rule calls the library "a directory of such files"; the rule-designer adds an entry without touching the app; `crates/runner/tests/rule_library.rs` already guards the directory's contents; and milestone 9 is to save its results there.
- It does not block the web. `Host::library` returns names and parse results, not paths, so `controls.rs`, the panel and every test are indifferent to where the entries came from. A web host adds a second source; nothing in milestone 6 is rewritten.
- **Which choice leaves less to redo:** B on both targets would, strictly: one code path, and `load_dir` would be needed by nobody in the app. The price is a build script or an index-plus-test now, and the rule-designer's no-rebuild loop. With the seam in place the difference is one function (`NativeHost::library`), which is small enough that I would not pay for B before a web build exists. The web milestone can then decide whether native should switch to the embedded library too (6.2).
- C is rejected for both milestones: it makes start-up asynchronous for ten files of about a kilobyte each.

### 2.8 Pause and single step: now

The backlog left this open. Tuning by hand needs it: pause, change three weights, resume or step. It costs one field, an early return and two keys. A pause through `Time<Virtual>::pause` was rejected in favour of the app's own flag, which depends on no Bevy time behaviour and is trivially tested.

### 2.9 The leftovers

| Leftover | Decision | Why |
|---|---|---|
| Zoom and drag in one frame pans by the pre-zoom scale | in, task 3 | `world_per_pixel` fixes it in a few lines |
| The pan-under-zoom test sets the projection area by hand | in, task 3 | the same change removes the reliance on `area`, so the test no longer fakes it |
| `main.rs` wiring untested | in, task 1 | this milestone adds two plugins and a library to the wiring; it is the moment the gap grows |
| A non-UTF-8 argument panics | in, task 1 | `main` is being rewritten anyway; five lines |
| `--help` is an unknown flag | in, task 1 | the app now has thirteen keys, and `--help` is where they are listed outside the window |

### 2.10 Frame-time budget

The step takes 1.1 ms of a 16.7 ms frame at 1,000 particles. What the UI adds per frame:

- `handle_keys`: a dozen key checks.
- `update_panel`: about 70 short strings built and compared; no entity is touched unless the model changed.
- Bevy lays the text out again only when a span changes, which happens on a key press, not per frame.

How it is checked:

1. A headless test runs 100 idle frames and asserts the span entities are the same entities afterwards.
2. An ignored timing test calls `panel_model` 10,000 times for 6 and for 256 colours; the verifier runs it in release and reports the mean. The bar is under 0.1 ms per call.
3. At the window, the title holds 60 steps/s with the panel shown, and still does while keys are pressed (checklist item 13).

### 2.11 Deliberately left out

- Mouse editing, sliders and any widget.
- Typing a value, a name or a description.
- Changing the colour count in the app. It comes from the rule set.
- Key repeat, undo, and zeroing a weight with one key.
- Flags for the library and save directories; both are fields of `NativeHost`, so a flag is a few lines later.
- Rescanning the library, or listing saved files in it.
- Recording when edits happened, and anything else that makes rules vary in time (milestone 7).
- Showing metrics in the app.
- A `paused` marker in the window title; the panel has it.
- **Everything web:** a web host, `web-sys` or `wasm-bindgen` as direct dependencies, `index.html`, a build tool, a deployment workflow, a URL query string, fps in the panel, and any `cfg(target_arch = "wasm32")` in the code. Section 6.

### 2.12 The platform seam (new)

The browser differs from a desktop in four things the app does: where start-up input comes from, what a `--rules` value can name, where the library is, and where a save goes. The question is how to keep those four from spreading.

| Option | What it is | Trade-off |
|---|---|---|
| **A. A `Host` trait, one object in a resource** | `host.rs`, section 1.14 | a second implementation (`MemoryHost`) runs in native tests, so web-shaped behaviour is tested before a browser exists; costs one `&dyn Host` parameter on `apply_action` |
| B. A `platform` module of free functions, two bodies selected by `cfg` | same four functions, no trait | less ceremony; but each body can be tested only on the target it compiles for, and wasm tests need a browser driver nobody has installed |
| C. No seam now, split later | the first design as written | zero cost now; later every `PathBuf` in `Controls`, `AppSetup`, the status text and the tests is touched again |

**Recommendation: A.** The deciding fact is that agents here verify by running native tests. With B the web half of the seam would be unverifiable until someone opens a browser. With A, `MemoryHost` already behaves like a page with no files, and the web milestone only has to write one more `impl Host`.

The cost to milestone 6 is small and was measured against the first design: one new file of about 80 lines plus the fake, one extra parameter, `save_dir` moving from `Controls` to `NativeHost`, a label instead of a path in `last_saved`, and `load_rules` and `utf8_args` moving out of `main.rs`. No task is added.

What the seam does not buy: `cargo check --target wasm32-unknown-unknown` passes whether or not the seam exists, because `std::fs` compiles for wasm and fails only when called. The gate (3.1) catches a different mistake: a dependency or an API that does not exist on wasm at all.

## 3. Verification

### 3.1 Automated tests

Gates for every task:

- `cargo test`
- `cargo clippy --all-targets -- -D warnings`
- `cargo fmt --check`
- `git diff --stat -- crates/sim` is empty
- **New:** `cargo check -p gameofme --target wasm32-unknown-unknown` finishes without error. The target is installed; the researcher measured 1 min 37 s for a first run in an empty target directory, and it is incremental after that. It builds under `target/wasm32-unknown-unknown/`, beside the native build and not instead of it. It is covered by the existing `Bash(cargo check *)` permission. It proves the app still compiles for the browser; it proves nothing about running there.

**`crates/rules`**

- `load_dir` on the real `rules/` returns ten paths in file-name order, all `Ok`.
- A temporary directory with a good file, a bad file, a hidden file, a `.TOML`, a subdirectory named `x.toml` and a text file gives exactly the good and the bad one, the bad one as `Err`.
- A missing directory is `Err`.
- `render_numbered("herds", 7, ..)` gives the file name `herds-007.toml` and text whose `parse` has `name == "herds-007"` and the same rule set bit for bit; it creates no file. Numbers 0 and 1000 and the bad bases below are `InvalidInput`.
- `save_numbered` twice gives `-001` then `-002`; the first file's bytes are unchanged after the second call; each file's bytes equal `render_numbered`'s text for its number.
- The saved file's `name` is its stem, and `load(path)` gives back the rule set bit for bit, for a 1-colour, a 6-colour random and a 256-colour rule set.
- A bad base (`""`, `"A"`, `"a/b"`, `"a.b"`) is `InvalidInput` and creates nothing, not even the directory.
- With `-001` to `-999` present, the call is an error and writes nothing.

**`host.rs`**

- `NativeHost` on the real `rules/`: `library()` has ten entries in file-name order named by stem, all `Ok`; on a missing directory it is `Err`.
- `NativeHost::load_rules` with the sample path gives the three-colour matrix and the name `sample`. The four existing `load_rules` tests move here unchanged in substance.
- `NativeHost::save` into a temporary directory returns the path as text and the file loads back.
- `utf8_args` passes plain arguments through and names the position of a non-UTF-8 one (Unix only).
- `MemoryHost`: `load_rules("herds")` finds its library entry; an unknown name is an `Err` that names it; two saves give labels ending `-001.toml` and `-002.toml`.

**`edit.rs`**

- Each row of the table in 1.5: one coarse and one fine press up and down from a grid value.
- Off-grid values: 0.4375 up by 0.1 is 0.5 and down is 0.4; `friction` 0.15 up by 0.1 is 0.2.
- Limits: a weight at 1 stays on "up"; `r_peak` stops at `r_attract` and at `r_repel`; a `max_speed` of 5000 stays on "up" and becomes 4950 on "down".
- Exhaustive: every grid value of every row converts back to an `f32` whose `{:?}` text is the short decimal.
- Property: 10,000 random nudges from random valid rule sets (the core's `Rng`, fixed seed) never return `Err`.
- `randomised` equals `RuleSet::random` with a fresh `Rng::new(rule_seed)`, keeps the parameters, and for 6 colours with default parameters equals `build_simulation(&config, rule_seed)`'s rules.

**`simulation.rs`** (headless, `MinimalPlugins`)

- Paused: 10 updates take 0 steps; resuming takes exactly one step per update, with no burst.
- `.` takes one step when paused and none when running.
- `Shift+R` rebuilds with the same seed and step 0; `generation` rises on `R`, `Shift+R` and `replace_rules`, not on `tweak_rules`.
- `tweak_rules` keeps positions and step count and pins the rules; with a different colour count it returns `ColourOutOfRange` and changes nothing.
- `replace_rules` with a 3-colour rule set gives particles with colours below 3 and equals `build_simulation_with_rules` for that seed.
- After any of them, pinned rules equal `sim.rules()`.
- The existing tests pass unmodified.

**`controls.rs`** (with `MemoryHost` unless a line says otherwise)

- Each key maps to its action; `Shift` selects the fine step; an unrelated key maps to nothing.
- A nudge through a key press changes `sim.rules()` by exactly the expected weight and nothing else.
- Unpinned, then one nudge, then `R`: the rules are kept. Unpinned and `R` alone: the rules follow the seed as before.
- Library: `]` three times visits entries 0, 1, 2; `[` from the first wraps to the last; an empty library sets the status and changes nothing.
- The guard: nudge, then `N` once changes no rule and sets the status; `N` again randomises. Nudge, `N`, arrow, `N` does not randomise.
- Save: the host holds one save whose text parses to `sim.rules()`; the status is `saved <label>`; a second `S` adds nothing and reads `already saved as <label>`; after another nudge `S` adds `-002`.
- A failing host: the status starts `save failed:`, `last_saved` is unchanged, and the simulation still steps.
- With `NativeHost` and a temporary directory: `S` creates the file and `gameofme_rules::load` of it equals `sim.rules()`. With a save directory that is a file, not a directory: `save failed:`.
- **The milestone's "done when":** nudge, save with `NativeHost`, load the file, and pass its rules to `gameofme_runner::run` with small settings (2 seeds, 200 steps, burn-in 100, 100 particles); the report has two seed runs. This needs `gameofme-runner` as a dev-dependency of the app (open question 4).
- **Reproducibility:** nudge five times, `Shift+R`, step 30 times; the particles equal `build_simulation_with_rules(config, seed, saved_rules)` stepped 30 times.

**`panel.rs`**

- The model for a fixed 3-colour state, asserted as exact text.
- The selected span follows the cursor; exactly one span is selected.
- 256 colours: at most 64 weight spans, and the headers show the cursor's real indices.
- `PAUSED at step N` appears only while paused; `(edited)` appears after a nudge.
- 100 idle frames leave the span entities unchanged; one nudge replaces them.
- `H` hides and shows the root.

**`camera.rs`**

- `world_per_pixel` for a 1280x720 window and a 1680x945 minimum is 1.3125 at scale 1 and 0.65625 at scale 0.5; a tall window uses the width rule; a zero-size window gives a non-finite value that `pan_offset` already turns into no movement.
- Scroll and drag in one frame: the pan uses the post-zoom scale.
- The existing drag tests pass with `refresh_projection` deleted.

**`main.rs` and `tests/verifier_cli.rs`**

- `add_game` on a headless app with seed 5, the sample rules and a `MemoryHost`: `SimState.seed` is 5, the rules are the sample's, and there is one camera, one particle mesh and one panel root after an update.
- `setup_from_args` with a `NativeHost` on the real `rules/` has a ten-entry library and the status `library: 10 entries`; with a seed and `--rules` it carries both.
- `setup_from_args` with a `MemoryHost` whose arguments are `["4", "--rules", "herds"]` carries seed 4 and the `herds` entry: the same function serves a host where `--rules` names a library entry.
- A host whose `library()` is `Err` gives an empty library and a status starting `no library:`; `setup_from_args` is still `Ok`.
- `--help` and `-h` give `Launch::Help`; as a process they print the usage and the keys to stdout and exit 0 without opening a window.
- A non-UTF-8 argument (Unix only) exits 1 with one `error:` line.

No headless behaviour metric applies to the milestone itself: it changes how rule sets are made, not how they behave. The metrics enter through the "done when" test above.

### 3.2 Window checklist

For a person. Run `cargo run -p gameofme -- 7` from the repository root. Report each failed item with the seed, the fps and steps/s from the title, and one sentence.

1. A panel is at the top left: a first line `rules: random per seed     seed 7` (five spaces before `seed`), a 6x6 grid of signed numbers, six parameters, a status line reading `library: 10 entries`, and two lines of keys. The columns line up.
2. Row and column numbers 0 to 5 are coloured red, yellow, green, cyan, blue, magenta, matching the dots. Positive weights are green, negative red.
3. One cell is highlighted. The arrows move the highlight and stop at the edges. The `selected:` line names the two colours and the value.
4. Press `=` several times on a cell between two colours you can see together. The number rises by 0.1 per press and stops at +1.00; those two colours visibly draw together. The first press on a random weight lands on the 0.1 grid, so it may move by slightly more or less than 0.1. `-` reverses it and stops at -1.00. With `Shift`, the step is 0.01. The first line now reads `rules: random 7 (edited)     seed 7`.
5. Press `Tab`. The highlight moves to the parameters. Lower `friction` to 0.5: everything speeds up. Raise `r_peak` until it stops; it stops at the value of `r_attract`. Lower `r_peak` until it stops; it stops at `r_repel`.
6. Press `Space`. The dots freeze, the first line shows `PAUSED at step N`, and the title's steps/s falls to 0. Press `.` five times: the dots move a little each time and N rises by 5. Change a weight while paused, then `Space`: the motion resumes without a jump.
7. Press `Shift+R`. The dots return to the same scatter as at the start of this seed, the title still says seed 7, and your edited numbers are still in the panel.
8. Press `R`. The title says seed 8, the scatter is new, and the panel's numbers have not changed.
9. Press `S`. The status line reads `saved saved-rules/random-7-001.toml` (the name keeps 7 although the title now says seed 8: the edit in item 4 pinned the rules of seed 7). Press `S` again: `already saved as saved-rules/random-7-001.toml`. The file exists.
10. Press `]`. Because step 4 left edits, the status says there are unsaved edits only if you changed something after saving; otherwise the first line begins `rules: archipelago`, the status reads `library: archipelago (1 of 10)`, the grid changes and the dots restart. Keep pressing `]`: the entries go in alphabetical order. At `sample` there are three colours and a 3x3 grid, and the highlight is still inside the grid. `[` goes back.
11. On `herds`, change one weight, then press `N`. The status reads `unsaved edits: S saves, the same key again discards` and nothing else changes. Press `N` again: the grid fills with new numbers, the first line begins `rules: random 8`, the status reads `random weights, rule seed 8`, and the dots restart.
12. Press `H`: the panel disappears and the whole world is visible. `H` again brings it back.
13. Watch the title for a minute with the panel shown, pressing `=` and `-` now and then: steps/s stays between 58 and 62.
14. Zoom in with the scroll wheel while dragging. The world stays under the cursor without a jump. `F` still resets the view, and dragging over the panel still pans.
15. Quit. Run `cargo run -q --release -p gameofme-runner -- saved-rules/random-7-001.toml`. It prints JSON with five seeds. Then run `cargo run -p gameofme -- 7 --rules saved-rules/random-7-001.toml`: the panel shows the numbers you saved, and the first line begins `rules: random-7-001`.
16. Run `cargo run -p gameofme -- --help`. It prints the usage and the key list and no window opens.

There is no browser checklist in this milestone. A draft for the web milestone is in 6.10.

## 4. Implementation tasks

Every task ends with all five gates of 3.1 passing: `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `git diff --stat -- crates/sim` empty, and `cargo check -p gameofme --target wasm32-unknown-unknown`. Section numbers refer to the design.

No task adds a dependency other than the dev-dependency of open question 4, writes a `cfg(target_arch = "wasm32")`, or creates a web file. An implementer who finds one necessary stops and reports.

**Parallelism.** Task 2 touches only `crates/rules` and can run alongside anything. Task 3 touches only `camera.rs` and can run alongside anything. Tasks 1, 4, 5 and 6 share `main.rs`, `host.rs` and `simulation.rs` and run in that order. Running two implementers in one working tree means the clippy hook of one sees the other's half-finished files; use separate worktrees for the parallel ones, or run them in sequence. The design does not depend on how the orchestrating session is launched.

1. **Launch wiring, arguments and the host seam (first half).** Files: `crates/app/src/main.rs`, `crates/app/src/host.rs` (new), `crates/app/tests/verifier_cli.rs`.
   - `host.rs`: the `Host` trait with `args` and `load_rules` only, `HostRes`, `NativeHost` with those two methods, `utf8_args`, and `MemoryHost` under `#[cfg(test)]` with the same two. Move `load_rules` and its four tests here from `main.rs`.
   - `main.rs`: `AppArgs.rules` becomes `Option<String>`; `--help` / `-h`; `Launch`, `AppSetup` (without `library`; `status` empty for now), `setup_from_args(host)`, `help_text`, `add_game`; reduce `main` as in 1.11.
   - Update the two tests that expect `unknown flag --help`.
   - Done when: the `host.rs` tests of 3.1 for `args`, `load_rules` and `utf8_args` pass; the `main.rs` tests that do not need the library pass, including the `MemoryHost` one; the process tests for `--help` and a non-UTF-8 argument pass; `main.rs` outside `main()` and its tests names no `std::fs`, `std::env`, `Path` or `PathBuf`; and the app still opens as before.

2. **Rule file directory and save functions.** Files: `crates/rules/src/lib.rs`, `crates/rules/tests/` (a new test file), `rules/README.md` (one paragraph on `saved-rules/`).
   - Add `load_dir`, `render_numbered` and `save_numbered` as in 1.8.
   - Done when: the `crates/rules` tests of 3.1 pass, `cargo test -p gameofme-rules` runs without building Bevy, and `cargo check -p gameofme-rules --target wasm32-unknown-unknown` passes.

3. **Camera scale fix.** File: `crates/app/src/camera.rs`.
   - Add `world_per_pixel`, use it in `pan_zoom_camera`, delete `refresh_projection` from the tests.
   - Done when: the `camera.rs` tests of 3.1 pass, including scroll and drag in one frame.

4. **Run control.** Files: `crates/app/src/simulation.rs`, `hud.rs`, `render.rs`. After task 1.
   - `paused`, `generation`, `tweak_rules`, `replace_rules`, `restart`, `SimWrites`; `Space`, `.`, `Shift+R`; `hud.rs` uses `generation`.
   - `tweak_rules` and `replace_rules` have no caller outside tests yet. Do not silence the dead-code lint for long: if clippy rejects them, mark them `#[allow(dead_code)]` with a comment naming task 5, which removes the attribute.
   - Done when: the `simulation.rs` tests of 3.1 pass and every existing test in the three files passes unmodified apart from the ordering change.
   - **First task a person can look at:** `Space` freezes the dots, `.` steps, `Shift+R` replays the seed, the title's steps/s reads 0 while paused.

5. **Editing, randomise, library and save.** Files: `crates/app/src/edit.rs` (new), `controls.rs` (new), `host.rs`, `main.rs`, `crates/app/Cargo.toml`. After tasks 2 and 4.
   - `host.rs`: add `LibraryFile`, `Host::library` and `Host::save` to the trait, to `NativeHost` (through `load_dir` and `save_numbered`) and to `MemoryHost` (through `render_numbered`), as in 1.14.
   - `edit.rs` as in 1.5; `controls.rs` as in 1.6 with `ControlsPlugin`; `setup_from_args` fills `AppSetup.library` and `status` from `host.library()`; `add_game` inserts `HostRes` and adds the plugin.
   - Until task 6 the status line is also written with `info!` whenever it changes, so the behaviour can be followed in the terminal.
   - Add `gameofme-runner` as a dev-dependency if open question 4 stands at its default.
   - Done when: the `edit.rs`, `controls.rs` and remaining `host.rs` and `main.rs` tests of 3.1 pass, including the runner test and the reproducibility test; the write contract of 1.2 holds by grep; and `edit.rs` and `controls.rs` pass the platform-free grep of 1.3.

6. **The panel.** Files: `crates/app/src/panel.rs` (new), `main.rs`. After task 5.
   - `PanelModel`, `panel_model`, `PanelPlugin`, the `H` toggle. Check each Bevy item of 1.13 against the source while building, and report which of the "not verified" items held.
   - Done when: the `panel.rs` tests of 3.1 pass, the `add_game` test finds one panel root, and the app runs 10 seconds without a panic or an error-level log line (the `run-app` skill).

7. **Documents.** The orchestrator's. Files: `CLAUDE.md` (current state, commands and keys, the three new `crates/rules` functions, the `Host` seam in one line, the wasm check among the commands), `BACKLOG.md` (milestone 6 status; the leftovers closed in sections 2 and 4; the pause decision; a new entry for the web build milestone where the user places it, pointing at section 6 of this design), `.claude/skills/run-app/SKILL.md` (the key table), `.gitignore` (per open question 2), and this design saved under `docs/design/`.
   - Done when: each file matches what was built.

8. **Verification.** The verifier, given the tasks and the diff, not the implementers' explanations.
   - Runs the five gates; runs the ignored timing test in release and reports the figures against 2.10; tries to break `nudge` (subnormal and extreme loaded values, 1 and 256 colours), the save path (a read-only directory, a full number range, a base built from an odd `--rules` file name) and the guard.
   - Checks the seam: the platform-free grep of 1.3, and that no test outside `host.rs`, `main.rs` and the two `NativeHost` cases in `controls.rs` creates a file.
   - Saves a file through the headless path, runs `cargo run -q --release -p gameofme-runner -- <file>` on it, and confirms the JSON is produced and is byte-identical on a second run.
   - Hands the checklist of 3.2 to a person. The milestone is `done` only when every item is reported.

## 5. Open questions for the user

Only what milestone 6 needs. Each has a default the work proceeds on if unanswered. Web decisions are in section 6.11.

**Answered on 2026-12-15: the user took the default on all six.** The web build is its own milestone, placed after milestone 7 (`BACKLOG.md`, 7b).

1. **A UI crate.** `bevy_egui` 0.43.2 works with Bevy 0.20 on paper and would give sliders and a clickable matrix for less code. It is a new third-party dependency in the app, which the project rules reserve for you. Seen from the browser: it does support wasm, but it brings `getrandom` into the wasm build, which the researcher expects to need a compiler flag (`getrandom_backend="wasm_js"`, unverified), where today's wasm build needs none. Default: no; keyboard and the built-in text panel, with the `Action` layer keeping egui possible.
2. **Is `saved-rules/` tracked by git?** Default: add it to `.gitignore`. Saved files are working material, and the repository is public; a rule set worth keeping is promoted into `rules/` with a metric box. (This directory exists only natively; a browser save is a download.)
3. **`R` while nothing is pinned.** Default: unchanged, random rules follow the seed until the first edit, switch or randomise. The alternative is that `R` always keeps the rules and `N` is the only way to new ones; it is simpler to explain and changes the default behaviour.
4. **The app's tests depending on the runner.** A dev-dependency on `gameofme-runner` lets one test prove the "done when" in-process. It adds nothing to the app binary, and nothing to a web build either: dev-dependencies are not compiled for it, and the wasm gate does not build them. Default: yes. Without it, the verifier runs the runner by hand on a file the save test leaves under `target/`.
5. **Step sizes and limits** in 1.5 are my judgment from the library's values, not something felt at a keyboard. Default: keep, and adjust after checklist items 4 and 5.
6. **The library stays a directory scan on the desktop** (2.7). The alternative, compiling the library into the app now, removes the "run from the repository root" requirement and is what a browser will need anyway, at the price of a rebuild whenever a rule file is added and a build script in this milestone. Default: scan now, decide again in the web milestone.

## 6. Deferred: web build (a later milestone)

**Nothing in this section is a milestone 6 task.** It records what was worked out for the browser requirement so the later milestone starts from findings, not from zero. The fact base is the researcher's report of 2026-12-15 (Bevy 0.20.1, wasm-bindgen 0.2.130) plus the source checks listed in 6.9. Nothing here has been built, linked or opened in a browser.

Assumed scope, the default while the user has not said otherwise: the same app with every control in the browser, one code base. **If the user chooses view-only instead**, drop the web save (6.3) and with it every direct `web-sys` use except reading the query string and writing the document title; keep the embedded library, the query string, the panel and the keys for pause, restart, library and camera. The editing keys could stay (they are platform-free and cost nothing) or be hidden. The dependency rule change shrinks but does not disappear.

### 6.1 What is already true

- The app passes `cargo check --target wasm32-unknown-unknown` today (researcher, verified), as do `gameofme-sim` and `gameofme-rules`. WebGL2 is in Bevy's default features; no flag is needed.
- Wasm Bevy is single-threaded and needs no special HTTP headers, so any static host works, GitHub Pages included.
- `std::fs`, `argv`, `stderr` and exit codes compile and do nothing useful. After milestone 6 all four are confined to `NativeHost` and `main()`.
- Logging goes to the browser console; panics too (`console_error_panic_hook`, checked).
- `getrandom` is not in the wasm dependency tree today.

### 6.2 Library on the web

- Recommended: embed at build time. A `build.rs` in `crates/app` lists `../../rules/*.toml`, sorted, and writes a generated `&[(&str, &str)]` of names and `include_str!` texts into `OUT_DIR`, with `cargo:rerun-if-changed=../../rules`. `WebHost::library` parses each with `gameofme_rules::parse`. A native test asserts the generated list equals `load_dir("rules")` entry for entry.
- The alternative to a build script is a hand-written index plus that same test. It is simpler to read and fails the test, instead of fixing itself, whenever a rule file is added. I prefer the build script: `build.rs` uses only `std`, so it is not a new dependency.
- Rejected: HTTP fetch of a manifest (asynchronous start-up, a manifest to generate, a second loading state) for ten one-kilobyte files.
- To decide then: whether `NativeHost::library` switches to the embedded list as well. Gain: one code path and no dependence on the working directory. Loss: a rule-designer's new file needs a rebuild before the app shows it (the runner, which is what the rule-designer tunes against, is unaffected).

### 6.3 Save on the web, and getting a rule set back in

| Option | Meets "scored by the runner" | Needs | Risk |
|---|---|---|---|
| **Download a `.toml`** | yes: the file lands in the downloads folder | `web-sys` (`Blob`, `Url`, an anchor element), `js-sys` | the click comes from Bevy's frame, not from the key handler; browsers usually allow one download per recent key press, unverified here |
| Clipboard | by pasting into a file | nothing new: `bevy_clipboard` is in Bevy's defaults with a wasm path | stricter user-gesture rules, Safari especially; an extra manual step |
| `localStorage` | no: the runner cannot read it | `web-sys` (`Storage`) | per browser, per origin; silently lost when site data is cleared |

- Recommended: **download** as the save. `WebHost::save` keeps a counter, calls `gameofme_rules::render_numbered(base, n, ..)` for the file name and text, makes a `Blob` of type `text/plain`, an object URL, an `<a>` with `href` and `download`, appends it, clicks it, removes it, and revokes the URL. It returns the label `download herds-001.toml`, so the status reads `saved download herds-001.toml`; better wording may want the host to return the whole status phrase, a small change to decide then.
- The app cannot know whether the browser kept the file, and after a page reload the counter starts at 001 again; the browser then renames the duplicate (`herds-001 (1).toml`) and the file's `name` no longer equals its stem. That is harmless outside `rules/`.
- **The "done when" from a browser:** press `S`, then run `cargo run -q --release -p gameofme-runner -- ~/Downloads/herds-001.toml` locally.
- **Getting a saved rule set back into the web app** (the native route is `--rules`): recommended as an optional last task, paste. A `V` key calls Bevy's `Clipboard::fetch_text()`, polls the `ClipboardRead`, runs `gameofme_rules::parse` and `replace_rules`. It is platform-free code with no new dependency and would work natively too. The browser will ask the user for permission. A file picker was rejected for a first version: it needs an `<input type="file">`, an asynchronous read and a callback bridge, about sixty wasm-only lines nobody can test without a browser. If the paste task is not taken, reopening is explicitly out of scope on the web and a saved file is reopened in the native app.
- Rejected: a tiny JavaScript function in `index.html` called through `#[wasm_bindgen] extern`, which would avoid `web-sys` and `js-sys`. Typed `web-sys` calls are checked by `cargo check` for the wasm target; a JavaScript snippet is checked by nobody until a person opens the page.

### 6.4 Start-up input on the web

- `WebHost::args` reads `window.location.search` and passes it to a pure, platform-free function, tested natively:

  ```rust
  /// `?seed=42&rules=herds` becomes `["42", "--rules", "herds"]`.
  pub fn args_from_query(query: &str) -> Result<Vec<String>, String>;
  ```

- Grammar: an optional leading `?`; pairs separated by `&`; each pair `key=value`; empty pairs skipped. Keys: `seed` (digits, as lenient as the command line) and `rules` (a library entry name: `a-z`, `0-9`, `-`, with an optional `.toml` suffix dropped). No percent-decoding: a value containing `%` or `+` is an error that says so. A key given twice is an error. An unknown key is ignored with one `warn!` line, because links pick up tracking parameters. `help` is ignored: the key list is in the panel.
- `rules=` names a library entry, never a path or a URL: `WebHost::load_rules(value)` looks the name up in the embedded library. Fetching an arbitrary URL is out of scope.
- Errors cannot be fatal: there is no terminal and no exit code. The web `main` turns `Err(message)` from `setup_from_args` into a default `AppSetup` (seed 1, no rules) whose `status` is `error: <message>`, also logged with `error!`. The panel's `Error` span style exists for this.

### 6.5 Keys and focus

- winit gives the canvas `tabindex="0"` and focuses it when the window is created (`Window::focused` defaults to true). Checked in source; whether a browser honours that focus on page load is unverified. `index.html` should still show a one-line hint under the canvas, "click the simulation, then use the keys", and the first click focuses it.
- `Window::prevent_default_event_handling` defaults to true, and winit then calls `preventDefault` on every key press and release while the canvas has focus, with no exception for modifier keys (checked).
  - Needed: without it `Tab` would move focus off the canvas, and `Space` and the arrows would scroll the page. All three are in the key table.
  - Cost: reload, devtools and other browser shortcuts stop working while the canvas has focus.
  - Recommendation: keep the default, do not make the canvas fill the page, and say in the hint line that clicking outside the simulation gives the browser its shortcuts back.
- Review of the key table: every binding is a plain key or `Shift` plus a key, none uses `Ctrl`, `Cmd`, `Alt` or a function key, and none is `/` or `'` (Firefox quick find). With the default in force no change to the table is needed. `S` with `Cmd` held would not save the page, since the event is suppressed; it also would not save the rules, since `actions_from_keys` should ignore keys while `Ctrl` or `Cmd` is held. That check is worth adding in the web milestone.

### 6.6 HUD

- **Correction to the research report:** the window title does not become the document title. In winit 0.30.13 the web `set_title` sets the canvas element's `alt` attribute (`winit-0.30.13/src/platform_impl/web/web_sys/canvas.rs` lines 115 to 116), and `bevy_winit` 0.20.1 writes the document title nowhere. So on the web the seed, particle count, fps and steps/s would be invisible.
- Recommended: on the web, `hud.rs`'s system also writes the same string to `document.title` (`web_sys::Document::set_title`, checked), and the panel gains one line, `1000 particles | 60 fps | 60 steps/s`, on both targets. A browser tab title is truncated and hidden when the tab is narrow, and steps/s is the evidence for the fixed timestep and for the browser performance check.
- That panel line changes twice a second, so the panel test "100 idle frames leave the span entities unchanged" must be reworded to exclude it, or the line must be its own text entity. That is why the line is not added in milestone 6.

### 6.7 Build, serve, host, and the dependency rule

**Tool chain: trunk.**

- It is installed (0.22.2), and its cache at `~/Library/Caches/dev.trunkrs.trunk/` already holds `wasm-bindgen-0.2.130`, the version in `Cargo.lock`, and `wasm-opt-version_131`. Nothing needs installing for the current lock file.
- Its flags `--release`, `--cargo-profile`, `--public-url`, `--dist` and `--offline` were read from `trunk build --help` here.
- The manual `wasm-bindgen` route is what Bevy's README documents and is the fallback; it needs `cargo install wasm-bindgen-cli --version 0.2.130`.
- The Bevy CLI is rejected for now: alpha, and nobody could confirm it supports Bevy 0.20.
- Unverified: that trunk builds this workspace layout, and the exact `index.html` attributes below, which are from memory.

**Files and commands (proposed, untested).**

- `crates/app/index.html`: a `<link data-trunk rel="rust" data-bin="gameofme" data-wasm-opt="s">`, a `<canvas id="gameofme-canvas">` inside a fixed-size wrapper, a "Loading..." text that the app removes on its first frame, and the hint line. The app sets `Window::canvas` to `#gameofme-canvas`. `fit_canvas_to_parent` stays false at first: Bevy's own doc warns that it can make the canvas grow on every resize if the parent's size depends on its children.
- Root `Cargo.toml`: a `[profile.wasm-release]` that inherits `release` with `opt-level = "s"` and `strip = "debuginfo"` (Bevy's quick-start setting).
- Local: `cd crates/app && trunk serve --cargo-profile wasm-release`, then open the address it prints. The bundle is `trunk build --cargo-profile wasm-release` into `crates/app/dist/`, which goes in `.gitignore`.
- Bevy features: keep the defaults at first. Trimming to `2d` and `ui` (dropping `3d` and `audio`) should shrink the `.wasm`, but it changes the native build as well, and a missing feature shows up as a missing plugin at run time, which only a person at the window would see. Do it as its own task, after the size has been measured, with the full window checklist rerun.
- GitHub Pages: an Actions workflow that installs the wasm target and trunk, runs `trunk build --cargo-profile wasm-release --public-url /gameofme/`, and deploys `dist/` with `configure-pages`, `upload-pages-artifact` and `deploy-pages`; the repository's Pages source set to "GitHub Actions". No headers are needed. No verified example of this exact combination was found.

**The dependency rule.** `CLAUDE.md` allows third-party dependencies in `crates/rules` and `crates/runner` only, plus Bevy in the app. A web host needs direct dependencies. This is a rule change only the user can approve. The exact list, all already in `Cargo.lock` through Bevy at these versions, so nothing new is downloaded or compiled:

```toml
[target.'cfg(target_arch = "wasm32")'.dependencies]
wasm-bindgen = "0.2"   # 0.2.130 in the lock file
js-sys = "0.3"         # 0.3.107
web-sys = { version = "0.3", features = [   # 0.3.107
    "Window", "Document", "Location", "Element", "HtmlElement", "Node",
    "HtmlAnchorElement", "Blob", "BlobPropertyBag", "Url",
] }
```

Proposed wording for the amended rule: "Third-party dependencies are allowed in `crates/rules` and `crates/runner`. `crates/app` depends on Bevy and, for the `wasm32` target only, on `wasm-bindgen`, `js-sys` and `web-sys`, used only in the web `Host` implementation and the web `main`. `crates/sim` has none."

### 6.8 Determinism across targets

- Section 2.3 already states the claim per target. `Shift+R` reproducing `--rules <saved file>` holds within the browser build and within the native build, not between them.
- Optional cheap check: a pure function in the app, `state_hash(&Simulation) -> u64` (FNV-1a over the bit patterns of positions and velocities; integer arithmetic only), printed by a native test for a fixed seed, rule set and 1,000 steps, and logged once with `info!` by the web build for the same inputs behind a `?hash=1` query key. A person compares the two numbers. Equal means the two `exp` implementations agreed on this run, which is evidence, not a guarantee. Different is the expected, harmless outcome and settles the question.

### 6.9 What was checked, and what nobody has verified

Checked in source under `~/.cargo/registry/src/index.crates.io-*/` for this amendment:

- `winit-0.30.13/src/platform_impl/web/web_sys/canvas.rs`: `tabindex="0"` when focusable (lines 100 to 108); `focus()` at creation when the window is active (148 to 150); `set_title` writes the `alt` attribute (115 to 116); `preventDefault` on `keydown` and `keyup` with no modifier check (276 to 303).
- `winit-0.30.13/src/platform_impl/web/window.rs` line 475: `prevent_default: true, focusable: true` by default.
- `bevy_winit-0.20.1/src/winit_windows.rs`: `.with_active(window.focused)` (line 124); `Window::canvas` used as a CSS selector, `with_prevent_default`, `with_append(true)` (269 to 291).
- `bevy_window-0.20.1/src/window.rs`: `canvas`, `fit_canvas_to_parent` (false), `prevent_default_event_handling` (true), `focused` (true) (lines 237 to 266 and 498 to 502).
- `bevy-0.20.1/Cargo.toml`: defaults `2d`, `3d`, `ui`, `audio` (2867); `default_platform` includes `bevy_clipboard`, `default_font`, `webgl2` (2887 to 2899).
- `bevy_clipboard-0.20.1/src/lib.rs`: `Clipboard::fetch_text() -> ClipboardRead`, `poll_result`, `set_text`, each with a `wasm32` branch; `ClipboardPlugin` is in `DefaultPlugins`.
- `bevy_app-0.20.1/src/panic_handler.rs` line 50: `console_error_panic_hook` on wasm.
- `web-sys-0.3.107`: the features `Blob`, `BlobPropertyBag`, `Url`, `HtmlAnchorElement`, `Location`, `Document`, `HtmlElement`, `Element`, `Node`, `Window`, `Storage` exist, with `Blob::new_with_str_sequence_and_options`, `BlobPropertyBag::set_type`, `Url::create_object_url_with_blob`, `Url::revoke_object_url`, `HtmlAnchorElement::set_href` and `set_download`, `HtmlElement::click` and `focus`, `Document::create_element`, `set_title` and `body`, `Location::search`, `Storage::get_item` and `set_item`.
- `Cargo.lock`: `wasm-bindgen` 0.2.130, `js-sys` 0.3.107, `web-sys` 0.3.107, `wasm-bindgen-futures` 0.4.80.
- `trunk build --help` and trunk's cache directory, as in 6.7.

Verified by nobody:

- That the app links, passes `wasm-bindgen`, loads and draws anything in a browser. Only `cargo check` has been run.
- That the one-mesh-per-frame rendering and the UI text panel work under WebGL2.
- Frame time and steps/s in a browser. The research estimate is 1.5 to 2.5 times the native step, from a 2019 paper.
- The size of the `.wasm`, raw and gzipped. The research has no reliable figure.
- That trunk builds this workspace, the `index.html` attributes, and `--public-url` on Pages.
- That the canvas really has focus on load, and how `Tab`, `Space` and the arrows behave in practice.
- That a download started from Bevy's frame, not from the key handler, is allowed without a prompt.
- That `std::fs` calls return an error and do not panic on wasm (relevant only if `NativeHost` were ever reached there).
- Which `expf` the wasm build links, and whether results match native.
- Whether the Bevy CLI supports Bevy 0.20; current WebGPU browser coverage.

### 6.10 Verification for the web milestone

Headless, by agents:

- The wasm `cargo check` gate, as in milestone 6.
- The platform-free tests run natively: `args_from_query`, the embedded-library-equals-directory test, everything from milestone 6.
- `trunk build --cargo-profile wasm-release` exits 0 and produces `dist/index.html`, a `.js` and a `.wasm`; report the `.wasm` size and its `gzip -9` size. This is not in the project's allow-list, so it needs the user's permission entry or approval.
- Optional: `wasm-bindgen-test` for `WebHost`. It needs `wasm-bindgen-test` as a dev-dependency, a `wasm-bindgen-test-runner` matching 0.2.130, and a headless browser with its driver. None is installed; not recommended for a first version.

Agents cannot see a browser unless the session has a browser tool; assume it does not. Browser checklist for a person, beside the window checklist of 3.2:

1. The page shows a loading text, then the simulation; report the seconds to the first frame, cold and after a reload.
2. The first frame matches the native app for seed 1 in kind: six colours, a filled world, the panel at the top left with lined-up columns.
3. Without clicking, press `Space`: report whether it pauses (focus on load). Click the canvas and repeat.
4. Each item 3 to 12 and 14 of the window checklist, in the browser.
5. `Tab`, `Space` and the arrows do not move focus or scroll the page. After clicking outside the canvas, the browser's reload shortcut works again.
6. `S` downloads `random-7-001.toml`; the status line names it. Run `gameofme-run` on the downloaded file: it prints JSON with five seeds.
7. `?seed=42&rules=herds` shows seed 42 and `rules: herds`; `?rules=nope` shows an `error:` status line and still runs.
8. Steps/s over a minute, from the panel line, in two browsers; report the numbers.
9. The `.wasm` size and gzip size the build reported.
10. The same on the hosted Pages address, if deployed.

### 6.11 Decisions the user will need to make then

Each with my default.

1. **Scope:** every control in the browser, or view-only. Default: every control.
2. **The dependency rule change** of 6.7, with that exact list. Default: approve.
3. **Tool chain:** trunk. Default: yes; it needs no install today.
4. **A GitHub Actions workflow and GitHub Pages on the public repository.** Default: local build and serve first, and deploy only after the browser checklist has passed locally.
5. **Trimming Bevy's features.** Default: not until the size is measured.
6. **Paste to reopen a rule set** (6.3). Default: as the last, optional task.
7. **Whether native also uses the embedded library** (6.2). Default: yes at that point, for one code path, if the rule-designer agrees to rebuild.
8. **Permission entries** for `trunk build` and `trunk serve` in `.claude/settings.json`. Only the user changes that list.

### 6.12 Proposed task outline

The riskiest unknown is whether the app renders in a browser at all: it compiles and has never been linked or run. So a spike comes first and may change everything after it.

- **W0. Spike (no code merged).** Build the app as it stands for the web with a throwaway `index.html` and `trunk serve`, and have a person open it. Report: does it draw, do keys reach it, steps/s, load time, `.wasm` size raw and gzipped, console errors. Needs only a person, a browser and permission to run trunk. It can be done at any time after milestone 6, or before it, since it needs none of milestone 6's code.
- **W1.** `index.html`, the `wasm-release` profile, `.gitignore`, the `Window::canvas` selector, build and serve commands in `CLAUDE.md`. Native unchanged.
- **W2.** The embedded library (`build.rs` and the equality test). Native-testable. Can run alongside W1 and W3.
- **W3.** `args_from_query`, pure and native-testable. Can run alongside W1 and W2.
- **W4.** `WebHost` (args, `load_rules` by name, library, save by download), the web `main` with non-fatal errors, the wasm-only dependencies. After W2, W3 and the rule change. Touches `host.rs`, `main.rs` and `Cargo.toml`.
- **W5.** The HUD: `document.title` and the panel line. Touches `hud.rs` and `panel.rs`.
- **W6.** Optional: paste to reopen; the cross-target hash; feature trimming with a full native window check.
- **W7.** The Pages workflow, if approved.
- **W8.** Verification and the browser checklist.

Native keeps working after each task because every web path is behind `cfg(target_arch = "wasm32")` or in a new file, and the native gates run on every task.
