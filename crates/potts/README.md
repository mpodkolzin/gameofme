# Cellular Potts prototype

Amoeba-like cells on a grid, after the Act model. The design, the sources and the measured results
are in `docs/design/10-cellular-potts-prototype.md`. Run everything below from the repository root.

## The web page

Build, and copy the page and the wasm file into `crates/potts/out/web/`, which git ignores. Do it once,
and again after a change to the Rust code or to `web/index.html`:

```bash
cargo rustc --release -p gameofme-potts --lib --features web-page --crate-type cdylib --target wasm32-unknown-unknown
mkdir -p crates/potts/out/web
cp crates/potts/web/index.html target/wasm32-unknown-unknown/release/gameofme_potts.wasm crates/potts/out/web/
```

If the target is missing, `rustup target add wasm32-unknown-unknown` installs it. Then serve that
directory, to this machine only. Stop the server with Ctrl+C:

```bash
python3 -m http.server 8000 --bind 127.0.0.1 --directory crates/potts/out/web
```

Do not serve the repository root instead: any local program could then read all of it, `.git/`
included, and perhaps a hostile website could too.

Open <http://127.0.0.1:8000/>. The page needs the server, because a browser
does not let a page opened as a file load the wasm file. It loads nothing else.

| Control | What it does |
|---|---|
| Pause / Resume | Stops and continues the run |
| Step | Pauses, then takes one step |
| Restart | Back to step 0 with the same seed. The run repeats exactly |
| Next seed | Adds 1 to the seed and restarts |
| Cells | 1 cell on 200x200 sites, or 50 on 256x256. Restarts with the same seed |
| Act | Off sets the Act strength to 0: the control, whose cells rest. Restarts with the same seed |
| Speed | The most steps per frame. The run goes on from where it is |

The numbers are the seed, the steps since the start, and the measured steps per second.

- The speed is counted in steps per frame, so a 120 Hz screen runs twice as fast as a 60 Hz one.
- A frame begins no further step after 12 ms, so a slow machine takes fewer steps than asked for.
  The measured number shows it.
- A hidden tab stands still, and goes on from the same step when it is shown again.

If an error happens during a run, the page shows it, stops and turns its controls off. Reload the page
to start again.

In the picture each cell has its own colour, a dim body and a bright outline. A region that has just
moved forward glows nearly white and fades over 20 steps. The edges of the grid are joined, so a
cell that leaves on one side comes in on the other.

## Checks

```bash
cargo fmt --check
cargo test -p gameofme-potts
cargo clippy -p gameofme-potts --all-targets -- -D warnings
cargo clippy -p gameofme-potts --lib --features web-page --target wasm32-unknown-unknown -- -D warnings
node crates/potts/web/check.mjs
```

`check.mjs` needs `crates/potts/out/web/` filled as above, and fails when a copy there is out of date.
It compares the state after 200 steps with the native
hashes in `web/hashes.txt`, which `cargo test` holds the native build to, and checks the picture's
size and content and the names that the page uses. It also runs the page's script on a stand-in for
the browser, to check that an error after loading is shown and stops the run. It cannot tell whether the page looks right.

## Measuring and drawing without a browser

```bash
cargo run -q --release -p gameofme-potts --example potts -- --help
```
