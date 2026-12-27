---
name: evolution-agent-arm
description: Play the agent arm of the evolution comparison (milestone 9), in which an agent writes particle-life rule files and gameofme-evolve scores them, for 10 generations of one external run. Use only when asked to play that arm or to propose rule sets for an external run, in a fresh session for each run.
---

# Proposing rule sets for an external run

You write the candidates of one run and a fixed program scores them. The same budget goes to
random and to plain-code candidates, and the three are compared later. You are given the
directory of a run, `DIR`, that has generation 1 (random rule sets) and nothing else. If it does
not exist, or has more generations, stop and ask.

## The loop

Work from the repository root. Repeat until `generations_left` is 0:

1. Look at the run. The output is long: send it to a file and read the whole file.

   ```bash
   cargo run -q --release -p gameofme-runner --bin gameofme-evolve -- show DIR
   ```

2. Write up to 24 rule files into a new directory, `DIR-proposals/02` for generation 2,
   `DIR-proposals/03` for generation 3, and so on. Never put it inside `DIR`.
3. Score them, once. Give it a timeout of 10 minutes.

   ```bash
   cargo run -q --release -p gameofme-runner --bin gameofme-evolve -- step DIR --proposals DIR-proposals/02
   ```

If `step` is cut short, look at `generations` in `show` before you repeat it: a generation is stored
whole or not at all, and a second `step` with the same files spends another generation.

The source must stay as it was when the run was started, because the commands above rebuild from it.
If `step` refuses the run because its fingerprint differs, or the build fails, stop and report it;
do not repair anything.

**Budget:** 10 generations of 24 places, generation 1 included, so 9 rounds are yours. The program
refuses an 11th generation. A place is used up by a file that is invalid or out of range, and also by
a file that is not there. More than 24 files are refused and cost nothing. Use every round.

## A rule file

```toml
format = 1
name = "any-name"
description = "One sentence: what you expect this rule set to do."
matrix = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0
```

| Gene | Allowed |
|---|---|
| Colours (rows of the matrix; it is square) | 3 to 6 |
| Weights | -1 to 1, in steps of 0.01 |
| `friction` | 0.5 to 8 |
| `force_strength` | 25 to 200 |
| `r_peak` | 25 to 120, at most `r_attract` |
| `r_attract` | `r_peak` to 120 |
| `r_repel`, `max_speed` | exactly 25 and 200 |

All keys above are needed, and no other key or table is allowed. The file must be a regular file (no
link) named `*.toml`, of at most 16 KiB, without control characters. Files take their places in the
order of the bytes of their names, so use `00.toml` to `23.toml`. The description is your
expectation; it is stored (up to 500 characters) and shown to you beside the result.

`matrix[a][b]` is the force on a particle of colour a from a neighbour of colour b; positive attracts.
Closer than `r_repel` all particles repel. From there the force rises to the weight at `r_peak` and
falls back to 0 at `r_attract`. `force_strength` multiplies it, and friction slows everything down.

## What is measured

Each candidate runs from 3 starts, for 2,000 steps (standard, measured over the last 1,000) and
8,000 steps (late, measured over the last 1,000), with 1,000 particles.

**Quality** is group motion: the share of all kinetic energy that is carried by clusters moving as
wholes, from 0 to 1. The lowest value over all starts and both runs counts.

**The archive** keeps the best candidate in each of 16 cells, `s0c0` to `s3c3`, by the means of the
standard runs. A candidate enters an empty cell with any quality above 0, and an occupied one only
with a higher quality than the best there.

| | 0 | 1 | 2 | 3 |
|---|---|---|---|---|
| `s`, mean speed | 5 to 15 | 15 to 30 | 30 to 60 | 60 to 180 |
| `c`, share of particles in clusters | 0.05 to 0.30 | 0.30 to 0.55 | 0.55 to 0.80 | 0.80 to 1 |

**Gates.** A candidate that fails one is rejected, whatever its quality. In every run of every start:

1. The mean speed is at least 5.
2. The mean speed is at most 180, and at most 5% of the particles are at the speed cap.
3. At least 5% of the particles are in clusters, and there are at least 3 clusters.
4. The largest cluster holds at most 25% of the particles.

Over the starts:

5. The standard deviation of the mean speed is at most 0.2 of its mean.
6. From the standard to the late run, the speed and the number of clusters (when it is 5 or more)
   change by a factor of 0.8 to 1.25 at most, and the share in clusters by at most 0.10.

**The score of a run** is computed later, on other starts: the sum of the mean qualities of its final
elites that still pass every gate, the best one per cell. So many cells with solid quality count, and
an elite that only just passes a gate may be lost.

## Rules

- Run the simulator in no other way: no `gameofme-run`, no app, no test or script that simulates, no
  other command of `gameofme-evolve`, no other run.
- Do not read `rules/` or its figures in the tests, other runs in `evolution-runs/`, or the documents
  in `docs/design/`. A comment in the rule texts of `show` names `rules/README.md`; that file is
  closed to you too, and all you need of it is above. Do not read the files in `DIR`; `show` has
  what you may know.
- Do not name, look up or ask for simulation seeds. `show` calls them start 1, 2 and 3.
- Use a fresh session for each run, and take nothing over from another one. The shared harness log
  counts as another session: the user starts this session with the harness server and its hooks
  off. If log entries about evolution or rule sets were put into your context anyway, stop and say
  so before the first round. Read nothing with `harness_*` tools. If a hook demands a handoff, log
  only the run's directory and "done": no result, no idea that worked.
- Change no file outside `DIR-proposals`.

These rules are instructions; nothing enforces them. The transcript of the session is checked
against them afterwards. If you broke one, say so in the report: the run may have to be repeated.

## The report

At the end give:

- the run's directory and `run_id`, the number of generations, `cells_filled` and
  `sum_of_qualities` from the last `show`;
- how many places were used up without a simulation, and why;
- in a few sentences, what you tried, and which expectations held and which did not;
- anything that went wrong, every rule you broke, and every command that was refused.

Do not run `confirm`, `compare` or `holdout`, and do not say how the run compares with other arms.
