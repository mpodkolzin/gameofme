---
name: score-controller
description: Score an adaptation controller (the [adaptation] table of a file in controllers/) with the project's one fixed command, and report the result in a fixed form. Use when asked to score, compare or judge a controller, or in an evaluator and optimiser loop over one.
---

# Scoring a controller

One command, always the same, so that the agent that tunes and the agent that scores use the
same yardstick. Run it from the repository root, and do not change the starts, seeds, steps or
burn-in: scores from different settings cannot be compared.

```bash
cargo run -q --release -p gameofme-runner -- controllers/hold-half.toml \
  --score-starts rules/chasers.toml,rules/drifters.toml,rules/droplets.toml,rules/frost.toml \
  --seeds 1-8 --steps 8000 --burn-in 4000
```

It uses every core and took 82 s on a busy 10-core machine. Give it a timeout of 10 minutes,
and run one score at a time. The same build and file give the same bytes, so there is no
reason to repeat a run.

## Reading the result

| Key | Meaning |
|---|---|
| `passed` | For every start and seed: held at least 0.8 of the readings after the burn-in, reached the band by the burn-in, and the control (both gains 0) held at most 0.2 |
| `score` | Mean share of all readings in the band, over starts and seeds; rewards reaching it early and staying |
| `starts[].min_held` | The worst seed's share after the burn-in |
| `starts[].latest_reached_at` | The slowest seed's step, or null if any seed never reached the band |
| `starts[].max_control_held` | The control's best seed; above 0.2 the start is no test |
| `starts[].max_saturated` | The largest share of readings with the bias at its limit |

A passing controller beats a failing one. Between two that pass, or two that fail, the higher
`score` wins.

## Reporting

Give the `[adaptation]` values that were scored, the whole JSON document, and the weakest
start: the one with the lowest `min_held`, or, when all starts pass, the lowest
`mean_in_band`. Report what was measured. The scorer does not suggest gains and does not edit
the controller.

## Rules

- Seeds 1 to 8 are for tuning. Held-out seeds are named in the milestone's design and are run
  once, at the end, by whoever closes the milestone. Never use them to choose between
  controllers.
- The optimiser may change only the `[adaptation]` table, and not `clustered_fraction`: a
  wider band is an easier question, not a better controller.
- A high score says that a number was held. It does not say that the picture is interesting.
