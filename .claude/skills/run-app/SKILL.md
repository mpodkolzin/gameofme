---
name: run-app
description: Launch the gameofme Bevy app to watch the particle simulation, or to smoke-test that it starts and runs without panicking. Use when asked to run, start, launch or show the app, or to confirm a change works in the real window rather than only in tests.
---

# Running the gameofme app

The app is the `gameofme` binary in `crates/app`. It opens a window and draws the simulation
core's particles.

A second binary in the same package, `gameofme-potts`, shows the Cellular Potts cells of
`crates/potts`. Start it with `cargo run -p gameofme --bin gameofme-potts`; it takes a seed,
`--cells 1|50` and `--no-act`, and `--help` lists its keys. The rest of this skill describes the
particle app; for an agent's smoke test of the second one, use `./target/debug/gameofme-potts` in the
script below. A window takes the user's keyboard focus, so open one only when it is needed.

## For a person

```bash
cargo run -p gameofme            # seed 1
cargo run -p gameofme -- 42      # a specific seed
cargo run -p gameofme -- 42 --rules rules/sample.toml   # a rule file; R keeps it
cargo run -p gameofme -- --help  # usage and the key list; opens no window
```

Run it from the repository root: the rule library is read from `rules/` and saves go to
`saved-rules/`, both relative to the working directory.

A rule file that cannot be loaded prints one `error:` line and exits with code 1 before any
window opens.

The first build compiles Bevy and takes several minutes. The window title shows the seed, the
particle count, frames per second and simulation steps per second. A text panel at the top
left shows the rule set's matrix and parameters, a cursor, a status line and the keys.

| Input | Effect |
|---|---|
| Arrows | Move the cursor over the matrix or the parameters |
| `Tab` | Switch the cursor between the matrix and the parameters |
| `=` / `-` | Raise / lower the selected value |
| `Shift` with `=` / `-` | The same in fine steps |
| `N` | New random weights, restart at this seed |
| `]` / `[` | Next / previous library rule set, restart at this seed |
| `S` | Save the rule set to `saved-rules/` |
| `Space` | Pause or resume |
| `.` | One step, while paused |
| `R` | Restart with the next seed |
| `Shift+R` | Restart with the same seed |
| `H` | Hide or show the panel |
| `F` | Reset the view |
| Left-drag | Pan |
| Scroll | Zoom |

Holding a key acts once; there is no key repeat. A save is written as
`saved-rules/<base>-NNN.toml` and never overwrites; the file can be given to `--rules` or to
the headless runner.

When reporting something you saw, give the seed from the title so it can be reproduced.

## For an agent

You cannot see the window. What you can establish is that the app starts, stays alive and logs
no errors.

Shell state does not carry between tool calls and a foreground `sleep` is blocked, so the
launch, the wait and the kill must be one script, and that script must itself be run in the
background. Write it to the session scratchpad, not the repository:

```bash
#!/bin/sh
# smoke.sh <repo> <log> [app arguments...]   e.g. smoke.sh . app.log 1 --rules rules/sample.toml
REPO="$1"; LOG="$2"; shift 2
cd "$REPO" || exit 2
cargo build -p gameofme || exit 2
./target/debug/gameofme "$@" > "$LOG" 2>&1 &
APP=$!
sleep 15
if kill -0 $APP 2>/dev/null; then echo "alive after 15s"; else echo "DIED EARLY"; fi
kill $APP; wait $APP; echo "exit status $?"
echo "suspicious lines: $(grep -ciE 'panic|error|warn' "$LOG")"
```

Expected output: `alive after 15s`, `exit status 143` (the status of a process ended by this
script's own `kill`), and `suspicious lines: 0`. A healthy log holds a few Bevy INFO lines
ending with `Creating new window gameofme`. The window title is not logged, so this run says
nothing about the seed, the frame rate or the step rate.

A clean run shows the app did not crash. It does not show that the picture is right. When a
change affects what is drawn or how input feels, say that a person must look, and tell them
exactly what to look for. The human checklist for the rendering milestone is in
`docs/design/02-rendering.md`, section 3.2; the one for rule files is in
`docs/design/04-rule-files-runner.md`, section 3; the one for the panel and the keys is in
`docs/design/06-interactive-controls.md`, section 3.2.
