# Milestone 10: Cellular Potts prototype (design, 2026-12-27)

**Question:** do these cells look and measure like living amoebae, first one cell, then 50?

**Early answer:** probably yes. A throwaway program (outside the repository) using the published values crawled on every seed tried, without tuning. With the Act strength at zero the cells stayed put. The prototype must show this with tested code and fresh seeds, and a person must judge the look.

Labels: **[paper]** the Act paper; **[scratch]** my throwaway runs (seeds 9001-9003, 3,000 or 6,000 steps, this machine); **[choice]** ours. Unlabelled expectations are inferred.

## 1. Rule

PMC showed a browser check, so the paper was read at its publisher: https://journals.plos.org/ploscompbiol/article?id=10.1371/journal.pcbi.1004280

- **Energy [paper]:** `H = sum J(kind u, kind v) over neighbouring sites of different cells + sum area_strength (a - A)^2 + sum perimeter_strength (p - P)^2`.
- **Copy [paper]:** pick a random site `u` and a random neighbour `v`. If their cells differ, try to copy u's id into `v`. Accept if the change is negative, otherwise with probability `exp(-change / T)`. One step (MCS) is as many attempts as there are sites.
- **Act [paper]:** subtract `act_strength / Max * (GM(u) - GM(v))` from the change. `GM` is the geometric mean of activity over the Moore neighbourhood within the same cell; one zero makes it zero. A newly taken site gets `Max` and loses 1 per step. Medium has 0.
- **Not stated in the paper, so chosen:**
  - `GM` includes the site itself (Artistoo does too).
  - Each unordered pair counts once in the adhesion sum.
  - Act uses the source cell's parameters, or the target's when the source is medium.

## 2. Decisions

| Topic | Decision | Reason |
|---|---|---|
| Place | `prototypes/cellular-potts/`, package `gameofme-potts`, own `[workspace]`, `Cargo.lock` and `.gitignore` (`/target`, `/out`) | The root `.gitignore` does not cover a nested `target` |
| Dependencies | None in the library; `png` for native builds only. No path dependency on `gameofme-sim` | Only `Rng` would be reused, and `cargo fmt --all` in a nested crate also rewrites path dependencies (tested) |
| Grid | Square, wrapped, `u16` id per site, 0 = medium, sides at least 128 | Simple; far wider than a cell |
| Neighbourhoods | Moore (8) for adhesion, perimeter and Act; **von Neumann (4) for copies** | The paper counts "edges and corners" in the perimeter. Four-way copies make the tearing rule exact |
| Tearing | A cell may lose `v` only if its sites among v's 4 neighbours are joined through v's ring of 8. 256-entry table; a cell's last site is never taken | Cells stay 4-connected by construction. The paper uses a constraint only with many cells |
| Activity | Store the expiry step per site: `activity = expiry.saturating_sub(step)` | No sweep each step |
| Area, perimeter | Integers per cell, updated from v's 8 neighbours | Exact, so the oracle can demand equality |
| Edge list of active sites | Left out | Already fast enough |
| Determinism | Own SplitMix64 with 53-bit `f64` draws; own `exp_neg` and a table of logarithms, built only from `+ - * /` and bit operations. No `mul_add`, no std `exp`, `ln` or `powf` | Basic IEEE operations are specified to the bit; std's functions are not. 53 bits, because the core's 24-bit draw is coarse for rare acceptances |
| Picture | PNG contact sheet first, then a **plain web page** (canvas and raw WebAssembly exports, no `wasm-bindgen`) | Agents can read PNGs. The page builds without Bevy and tests the browser requirement now |

**Rejected windows:** Bevy means several minutes of build and a second large `target` before the model has earned it. `minifb` is light but proves nothing about browsers.

**Later features.** These choices keep them open:
- Parameters are one plain value, with kinds from the start.
- The energy change is computed where both cells are known, so chasing can add an ordered-pair term.
- Cells live in a growable list and ids are not reused, so division can append.

**Left out:** file format, shared trait, evolution, division, chasing, live editing.

## 3. Modules and types

- `math`: `Rng`, `exp_neg(x)`, `LnTable`
- `params`: the values below, with `validate()`
- `lattice`: `Lattice`, wrapped neighbours, connectivity table
- `model`: `Potts`
- `metrics`: `Tracker`, `CellFigures`, gates
- `picture`: `render(&Potts) -> Vec<u8>` (RGB)
- `web`: wasm32 only
- `src/bin/potts.rs`: `measure` and `sheet`

```rust
pub struct PottsParams { pub temperature: f64, pub kinds: Vec<Kind>,
    pub adhesion: Vec<i64> }           // (kinds+1)^2, symmetric, index 0 = medium
pub struct Kind { pub target_area: i64, pub area_strength: i64,
    pub target_perimeter: i64, pub perimeter_strength: i64,
    pub act_strength: f64, pub act_max: u32 }
pub struct Setup { pub width: u32, pub height: u32, pub cells: Vec<u16>, pub seed: u64 } // kind per cell
impl Potts {
    pub fn new(params: PottsParams, setup: &Setup) -> Result<Potts, PottsError>;
    pub fn step(&mut self);            // one MCS
    pub fn energy(&self) -> i64;       // full recomputation, without Act
    pub fn state_hash(&self) -> u64;
}
```

**Seeding:** one cell is a disc of radius 12 in the centre. Many cells are discs of radius 9 on a grid jittered by up to 4 sites; refuse a setup where they could touch. They grow to size during burn-in.

**Centroids:** every 10 steps, average each site's shortest wrapped offset from the cell's previous centroid, and add that to an unwrapped track. Never average raw coordinates.

**Starting values [paper]:** T 20; area 500, strength 50; perimeter 340, strength 2; J(cell, medium) 20; J(cell, cell) 100; Act strength 200, Max 20. World 200x200 for one cell [paper], 256x256 for 50 [choice].

## 4. Pass criteria (fixed before tuning)

Discard 1,000 steps, then sample every 10. Measure 10,000 steps for one cell and 3,000 for 50. `dN` is the root-mean-square centroid displacement over N steps. A resting cell is about 25 sites across. For 50 cells, average the crawl and shape figures over cells.

| Property | Pass | Control (Act 0) | Scratch: Act / control |
|---|---|---|---|
| Whole | Flood fill finds one piece per cell in every sample; area within 10% of target; no cell lost | same | one piece at the end of each run |
| Not held only by the rule | Copies refused for tearing at most 2% of accepted copies | reported only | about 0.5% / not gated |
| Crawls | `d500` >= 20 sites | `d500` <= 4 | 28-43 / 1.5-1.7 |
| Persistent | `d100 / d10` >= 6 | <= 4 | 8.0-8.9 / about 3 |
| Shape | Mean elongation >= 1.5 | reported only | 2.1-2.4 / 1.2-1.4 |
| Keeps changing | Standard deviation of elongation over time >= 0.35 in each half of the run | <= 0.3 | 0.68-0.78 / 0.10-0.17 (whole run) |

`d100 / d10` is 10 for a straight line and 3.16 for a random walk. Elongation is the square root of the ratio of the principal moments.

**Seeds:**
- Tuning: 1-8 for one cell, 1-4 for 50. All must pass.
- Held out, run once: 101-116 for one cell (at least 15 of 16) and 101-104 for 50 (all).
- The control uses the same seeds and must pass on all of them.
- The scratch runs informed these thresholds, so seeds 9001-9003 count for neither set.

**The numbers do not settle the look.** The user must also say the cells look alive.

## 5. Tests and speed

**Fast tests:**
- **Oracle:** in a small crowded world with two kinds, for at least 2,000 accepted copies, the incremental change equals `energy()` after minus before, exactly. Stored areas and perimeters equal a recount.
- Act is not part of H, so compare it with a literal product and root, within 1e-9.
- The connectivity table matches brute force for all 256 rings. Flood fill finds one piece per cell after 200 steps.
- `exp_neg` and `LnTable` agree with std within 1e-12 relative. `Rng` matches published SplitMix64 outputs.
- Same seed, same hash; one pinned hash. A centroid crossing an edge does not jump.
- A short crawl against its control, one seed.

**Batch checks:** 100,000-step runs, many more seeds, lattice direction bias, step time in a browser.

**Step time [scratch]:** 0.18 ms (one cell, 200x200), 0.56 ms (50 cells, 256x256), 1.0 ms (50 cells, 400x400), against 16.7 ms per frame. WebAssembly was not measured. A cell moves about 0.14 sites per step, so start the page at 2 steps per frame.

## 6. Cargo and hooks (tested on a scratch copy of this layout)

- With its own `[workspace]` table, the nested crate stays out of root builds, and the root `Cargo.lock` is unchanged.
- **`fmt-on-edit.sh`** formats only the root workspace.
- **`clippy-on-stop.sh`** notices the new `.rs` files but checks only the root, so **its pass says nothing about the prototype**.
- Root `cargo test` skips the prototype too. Run instead, from the repository root:

```bash
M=prototypes/cellular-potts/Cargo.toml
cargo fmt --manifest-path $M
cargo test --manifest-path $M
cargo clippy --manifest-path $M --all-targets -- -D warnings
cargo check --manifest-path $M --lib --target wasm32-unknown-unknown
cargo run -q --release --manifest-path $M --bin potts -- measure --cells 1 --seeds 1-8
```

The allow-list has no entry for the last command, so agents will be prompted. Only the user can add one.

## 7. Tasks

Each also needs the fmt, test, clippy and wasm commands above to pass, and no existing Rust, Cargo or `rules/` file changed.

1. **Foundations:** crate, `math`, `params`, `lattice`. Done when their tests pass, including all 256 rings.
2. **Model:** seeding, step, Act, counters. Done when the oracle, recount, Act, wholeness and determinism tests pass.
3. **Metrics:** `Tracker`, the gates as named constants, and `measure`, which prints each figure with pass or fail, with `--act 0` for the control. Done when tests on made-up tracks pass (straight line, random walk, edge crossing) and seed 1 runs.
4. **Contact sheet:** `sheet` writes 12 frames as one PNG to `out/`: cells coloured by id, activity as a glow, an outline. Done when an agent has opened the Act and control sheets and described both.
5. **Judge the numbers:** run the tuning seeds; tune only if they fail, then run the held-out seeds once. Done when the results, pass or fail, are recorded in this document.
6. **Web page:** `web.rs`, one HTML file, a README with the build and serve commands. Controls: pause, restart, next seed, 1 or 50 cells, Act on or off, speed. Done when a Node script gets the same state hash from WebAssembly as the native build after 200 steps.
7. **The user looks;** record the verdict in `BACKLOG.md` and `CLAUDE.md`, and queue the batch checks.

A reviewer reads the diff after tasks 2 and 6.

## 8. Risks

| If | Then |
|---|---|
| Crawl or shape fails on tuning seeds | Vary Max from 20 to 40, then Act strength from 150 to 300. Do not move the thresholds |
| Tearing refusals pass 2% | Lower the Act strength; the rule is hiding cells that would break |
| Motion looks jittery or aimless | Raise Max. At 80, scratch cells glided far straighter but were longer and crescent-like: keratocytes, not amoebae |
| Edges look blocky | Smooth the drawing only |
| Cells favour the grid's axes | Report it; try Moore copies, which need a new tearing rule |
| Native and WebAssembly hashes differ | Compare after each step to find the first difference; suspect a std float function |
| Held-out seeds fail | Record the failure. Retune only with new held-out seeds agreed with the user |

## 9. Questions for the user

1. **Erratic amoebae or smooth gliders?** Default: amoebae (Max 20), which turn about every 100-200 steps.
2. **Is a browser page acceptable as the first window?** It needs a one-line local server. Default: yes; Bevy waits until the model is accepted.
3. **Should the two hooks also cover the prototype?** Default: no; agents run the commands in section 6.

## 10. Result of task 5 (2026-12-27)

Default parameters throughout: nothing was tuned and no threshold was changed. Lowest and highest
value over the seeds:

| Figure | Tuning, 1 cell (1-8) | Held out, 1 cell (101-116) | Tuning, 50 (1-4) | Held out, 50 (101-104) |
|---|---|---|---|---|
| `d500`, Act | 34.0-42.2 | 30.5-42.8 | 28.1-29.8 | 27.4-29.8 |
| `d500`, control | 1.5-2.0 | 1.4-2.1 | 1.6-1.7 | 1.7 |
| `d100 / d10`, Act | 8.3-8.6 | 8.3-8.7 | 8.0-8.1 | 8.1-8.2 |
| `d100 / d10`, control | 2.9-3.4 | 3.0-3.4 | 3.1-3.2 | 3.2 |
| Worst area error, Act | 0.4-0.6% | 0.4-0.6% | 0.6% | 0.6% |
| Worst area error, control | 0.2% | 0.2-0.4% | 0.2-0.4% | 0.4% |
| Elongation, Act | 1.96-2.20 | 2.03-2.27 | 2.11-2.16 | 2.11-2.13 |
| Elongation sd per half, Act | 0.59-0.79 | 0.50-0.90 | 0.63-0.66 | 0.61-0.66 |
| Elongation sd per half, control | 0.08-0.20 | 0.08-**0.32** | 0.11-0.13 | 0.11-0.12 |
| Refused / accepted, Act | 0.29-0.54% | 0.30-0.59% | 0.42-0.48% | 0.44-0.46% |
| Seeds that pass, Act | 8 of 8 | 16 of 16 | 4 of 4 | 4 of 4 |
| Seeds that pass, control | 8 of 8 | **15 of 16** | 4 of 4 | 4 of 4 |

**Strictly, the held-out test did not pass.** Section 4 asks the control to pass on all seeds, and one
lone resting cell varied its elongation by 0.318 in the second half of its run, above the limit of 0.3.
Every criterion for the Act cells passed on every seed, no cell broke or was lost, and that control
did not crawl. The limit came from three scratch seeds, and stays as it was. The held-out seeds are
spent: any retuning needs new ones.

**For 50 cells the pass is of the average over cells,** as section 4 asks, not of every cell. With seed 1
the slowest cell has a `d500` of 17.4 (gate 20), and the lowest elongation sd of a half is 0.333 (gate
0.35).

A second reviewer recomputed four runs from raw grids with a separate script and matched `measure` to
all printed decimals. The held-out runs were not repeated.

**From the review of tasks 1 and 2:** no defect in the physics. In a short probe there was no drift
and no preference for the grid's axes. "Exact" in section 2 overstates the tearing rule: it never lets
a cell break, but it also refuses some copies that would not break it (about 5% of refusals with Act,
28% without), so a resting cell can keep medium trapped inside: 45% of the control's samples, 2% with
Act. A cell engulfed by another may be unable to get out, which matters if chasing is added.
