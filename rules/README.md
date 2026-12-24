# Rule files

A rule file is one rule set: an interaction matrix and the six shared parameters, with a name
and a description. It may also have a table of conversions (colour changes on contact; see
"Conversions"), a table of energy rules (a particle runs out of energy and changes colour; see
"Energy") and a table of adaptation (a controller that shifts the weights while the simulation
runs; see "Adaptation"). Files are TOML. They are read and written by `crates/rules`
(`gameofme_rules::load`, `parse` and `to_toml`).

This directory is also the rule library, and [`LIBRARY.md`](LIBRARY.md) is its index: one
section per entry with its behaviour, its tested metric ranges, measured figures and what a
person should look for in the app. The naming rule: an entry is the file `rules/<slug>.toml`,
with the slug in lower case with hyphens, and its `name` is equal to the slug. `sample.toml`
is the format sample and not an entry. Tests in `crates/runner/tests/rule_library.rs` check
the names, and that the index has exactly one `## <slug>` heading per entry.

**Saved rule sets go to `saved-rules/`, never here.** A rule set saved from the app is written
to the directory `saved-rules/` under the working directory (created on the first save), by
`gameofme_rules::save_numbered`. This directory is the curated library, and its tests reject
any file that has no row of metric ranges; moving a saved file into it is a deliberate step
with an index section and a metric box. A saved file is named `<base>-NNN.toml`: `<base>` is
made only of `a-z`, `0-9` and `-` and says where the rule set came from (`herds`, `random-7`),
and `NNN` is the first number from `001` to `999` not already taken for that base, so a save
never overwrites a file. A save whose text is larger than the load limit of 4 MiB (4,194,304
bytes, `gameofme_rules::MAX_FILE_BYTES`) is refused by `render_numbered` and `save_numbered` and
nothing is written, since the file could not be loaded again; only a rule set with tens of
thousands of conversion rules is that long. A save carries the conversions, the energy
table and the adaptation of the rule set, never the state of a run (no positions, colours,
energies or adapted weights). The file's `name` key equals its file name without
`.toml` (`saved-rules/herds-001.toml` has `name = "herds-001"`). It is an ordinary rule file:
load it with `--rules`, or give it to the runner. `gameofme_rules::load_dir` lists the rule
files of a directory, which is how the app reads this library.

## Example

A complete file (`rules/sample.toml`):

```toml
# gameofme rule file. Format reference: rules/README.md
format = 1
name = "sample"
description = """
Format sample: three colours, each drawn to the next and pushed away by the previous.
Not a library entry; its behaviour has not been characterised.
"""

# matrix[subject][other]: the force on a particle of colour `subject` (the row)
# from a neighbour of colour `other` (the column). Positive attracts. Range [-1, 1].
# The number of rows is the number of colours; every row has that many entries.
matrix = [
    [ 0.4,  0.7, -0.5],
    [-0.5,  0.4,  0.7],
    [ 0.7, -0.5,  0.4],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0
```

## Keys

| Key | Required | Type | Meaning |
|---|---|---|---|
| `format` | yes | integer | The format version, from `1` to `4`; see "Format version". |
| `name` | yes | string | A short name for the rule set. |
| `description` | no | string | Free text. Empty when left out. |
| `matrix` | yes | array of arrays of numbers | The interaction weights; see below. |
| `[params]` | yes | table | The six parameters below. All six are required. |
| `params.r_repel` | yes | number | Below this distance particles repel, whatever the matrix says. |
| `params.r_peak` | yes | number | The distance at which the matrix weight applies in full. |
| `params.r_attract` | yes | number | At and beyond this distance there is no interaction. |
| `params.force_strength` | yes | number | Multiplies the summed force before it changes the velocity. |
| `params.friction` | yes | number | Velocity decays by `exp(-friction * dt)` every step. |
| `params.max_speed` | yes | number | Cap on a particle's speed. |
| `[conversion]` | no | table | Colour changes on contact; see "Conversions". Needs `format = 2`. |
| `conversion.radius` | yes, in the table | number | The contact distance: two particles are in contact when they are closer than this. |
| `conversion.rules` | yes, in the table | array of inline tables | The conversion rules, at least one. |
| `by` (in a rule) | yes | integer | The colour that converts. |
| `from` (in a rule) | yes | integer | The colour that is converted. |
| `to` (in a rule) | yes | integer | The colour it becomes. |
| `probability` (in a rule) | yes | number | The chance per step and per pair in contact, in `[0, 1]`. |
| `gain` (in a rule) | no | number | The energy the converting particle receives. `0` when left out. Needs `format = 3`; see "Energy". |
| `[energy]` | no | table | Energy and starvation; see "Energy". Needs `format = 3`. |
| `energy.initial` | yes, in the table | array of numbers | Per colour: the energy a particle has when it becomes that colour. |
| `energy.drain` | yes, in the table | array of numbers | Per colour: the energy a particle of that colour loses per second. `0` means it never starves. |
| `energy.starve_to` | yes, in the table | array of integers | Per colour: the colour a particle of that colour becomes when its energy runs out. |
| `[adaptation]` | no | table | A controller that shifts all weights to hold a clustering target; see "Adaptation". Needs `format = 4`. |
| `adaptation.clustered_fraction` | yes, in the table | array of two numbers | The band to hold, `[low, high]`: the share of particles that are in a cluster. |
| `adaptation.every` | yes, in the table | integer | Steps between two readings, at least 1. |
| `adaptation.integral_gain` | yes, in the table | number | Bias added per second, per unit of error. |
| `adaptation.proportional_gain` | yes, in the table | number | Bias per unit of error. |
| `adaptation.bias_limit` | yes, in the table | number | The bias stays between minus this and plus this. In `[0, 2]`. |

Any other key or table is an error, so a typo such as `frictoin` is reported and not ignored.
There are no defaults for the parameters, for the contact radius, for the four required keys
of a conversion rule, for the three arrays of `[energy]` or for the five keys of
`[adaptation]`. The one key with a default is
`gain`, which is `0` when left out.

A number may be written as an integer (`2` for `2.0`). The colours of a conversion rule,
the entries of `starve_to` and `adaptation.every` are the other way round: they must be
integers, and `1.0` is a type error.

## How numbers are read

Every number is read as a 64-bit float and then narrowed to the nearest 32-bit float, which is
what the simulation stores. Nothing is reported when the narrowing changes the value:

- A value too small for a 32-bit float becomes 0 and loads: `1e-46` and `1e-300` are both
  read as `0.0`, as a weight or as a parameter.
- Digits beyond 32-bit precision are dropped: `1.00000000001` is read as `1.0`, so it is a
  legal weight.
- A finite value too large for a 32-bit float becomes infinite and is rejected as such: the
  message for `1e300` says the value is `inf`, not `1e300`.
- A value that narrows to a 32-bit subnormal (roughly between `7e-46` and `1.18e-38`, for
  example `1e-40` or `1e-45`) is rejected as a parameter and accepted as a weight.

## The matrix

- **Row = subject, column = other.** `matrix[subject][other]` is the force on a particle of
  colour `subject` from a neighbour of colour `other`. It is the value the core returns from
  `RuleSet::weight(subject, other)`.
- **Positive attracts**: the subject is pulled toward the other. Negative pushes it away.
- **Every weight is in `[-1, 1]`.**
- The matrix need not be symmetric. `matrix[0][1]` and `matrix[1][0]` are separate weights,
  and unequal ones are what make one colour chase another.
- **The number of rows is the number of colours**, from 1 to 256. Every row must have exactly
  that many entries. There is no separate colour-count key.
- Colours are numbered from 0 in the order of the rows.

In the example, row 0 is `[0.4, 0.7, -0.5]`: colour 0 is drawn to its own kind (0.4), drawn
more strongly to colour 1 (0.7), and pushed away by colour 2 (-0.5).

## Parameter rules

- Each parameter is finite and not negative. Zero is allowed. `nan` and `inf` are rejected,
  and so is a value that is subnormal as a 32-bit float (`1e-40`). A value smaller still
  (`1e-46`) is read as 0 and accepted; see "How numbers are read".
- `r_repel <= r_peak <= r_attract`.

## Conversions

A file with `format = 2` may end with a `[conversion]` table. Without the table no particle
ever changes colour, which is every rule set of format 1.

```toml
# A particle of colour `by` within `radius` of one of colour `from` turns it into `to`
# with this probability per step and per pair; 1.0 is certain.
[conversion]
radius = 20.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.2 },
    { by = 1, from = 2, to = 1, probability = 0.2 },
    { by = 2, from = 0, to = 2, probability = 0.2 },
]
```

- **A rule reads "`by` turns `from` into `to`".** The first rule above: a particle of colour
  0 in contact with one of colour 1 turns it into colour 0. The particle count never changes,
  and a converted particle keeps its position and velocity.
- **Contact is a distance below `radius`.** A distance equal to `radius` is not contact, so a
  radius of 0 switches every rule off. There is one radius for the whole table.
- **`radius` is at most `params.r_attract`**, and otherwise follows the rule of a parameter:
  finite, not negative, not subnormal. Equal to `r_attract` is allowed.
- **`probability` is per step and per pair.** Each step, every pair in contact that a rule
  covers is tried once with that chance, so a particle touched by several converters is more
  likely to turn than one touched by a single converter. `1.0` is certain and `0.0` never
  converts; a rule with `0.0` is allowed and is a rule that is switched off. The value must be
  in `[0, 1]`. The chance is per step, not per second.
- **One rule per (`by`, `from`) pair.** Two rules with the same `by` and the same `from` are
  an error, whatever their `to`.
- **`from` and `to` differ.** A rule that turns a colour into itself is an error. `by` may
  equal `from` (a colour converts its own kind) and `by` may equal `to`, as above.
- **`by`, `from` and `to` are colours**: integers from 0, below the number of matrix rows.
- **`rules` has at least one rule.** For a rule set without conversions, leave the table out.
- All the conversions of a step are decided from the colours at the start of the step. When
  several converters succeed on one particle, the nearest one decides its new colour.
- The order of the rules has no effect on the simulation. It is kept when a file is read and
  written, and error messages number the rules from 0 in that order.

Written out by the code, the table has one rule per line, as above.

## Energy

A file with `format = 3` may have an `[energy]` table, and its conversion rules may carry a
`gain`. Without the table no particle has energy and nothing starves, which is every rule
set of formats 1 and 2.

```toml
# A particle of colour `by` within `radius` of one of colour `from` turns it into `to`
# with this probability per step and per pair; `gain` is the energy the converter receives.
[conversion]
radius = 60.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.008, gain = 1.5 },
]

# One entry per colour. A particle loses `drain` energy per second; at zero it becomes
# `starve_to` with that colour's `initial` energy. A colour with drain 0 never starves.
[energy]
initial = [3.0, 0.0, 6.0]
drain = [1.0, 0.0, 1.0]
starve_to = [2, 1, 1]
```

Read with colour 0 as a predator, 1 as prey and 2 as grass: a predator turns prey into
predators and receives 1.5 for each; a predator that has not eaten for long enough becomes
grass; grass becomes prey after a while; prey never starves.

- **All three arrays are required, and each has one entry per colour**, in the order of the
  matrix rows. Entry `c` is about colour `c`.
- **`initial[c]` is the energy a particle has when it becomes colour `c`**, by a conversion
  or by starving. A particle that changes colour does not keep its old energy.
- **`drain[c]` is the energy a particle of colour `c` loses per second** of simulated time
  (not per step). A colour with a drain of `0` never starves, whatever its energy.
- **At zero energy or below, a particle of colour `c` becomes `starve_to[c]`**, with that
  colour's `initial` energy. `starve_to[c]` may be `c` itself: the particle keeps its colour
  and its energy is refilled.
- **With a drain of 1, energy reads as seconds.** This is the convention for writing a table:
  `initial = 3.0` with `drain = 1.0` is a particle that lasts 3 seconds without a gain, and a
  `gain` of 1.5 is a second and a half more. A colour that only waits and then changes (the
  grass above) is `initial` = the delay in seconds, `drain = 1.0`, and no gain.
- **`gain` is the energy a conversion gives to the particle that converts** (`by`), not to
  the one converted, which gets `initial` of its new colour. It is optional and `0` when left
  out. There is no upper limit on a particle's energy.
- **Energy has limited precision, so keep gains and initial energies small.** Energy is a
  32-bit float (`f32`). Once a particle's energy is so large that one step's drain
  (`drain * dt`) is below half a unit in the last place of that energy, subtracting the drain
  no longer changes it, and the particle never starves. With `drain = 1` and the default
  timestep of 1/60 that is any energy above 524,288; between 262,144 and 524,288 the energy
  still falls, but at about twice the stated rate. Below that the rate is off too: about 6%
  slow between 32,768 and 262,144 (1/64 per step instead of 1/60) and about 5% fast between
  16,384 and 32,768 (9/512 per step). Gains and initial energies should stay
  far below those figures. Validation does not bound them: a value this large is accepted
  like any other.
- **A `gain` other than `0` needs the `[energy]` table.** A file with such a gain and no
  table is an error, since the gain would do nothing.
- **`initial`, `drain` and `gain` follow the rule of a parameter**: finite, not negative, not
  subnormal. `starve_to` holds colours: integers from 0, below the number of matrix rows.
- **At the start of a run a particle does not have the full `initial` of its colour** but a
  fraction of it in `(0, 1]` that depends on the particle's index, so that the particles of
  a colour do not all starve on the same step. Only the start is staggered.
- **A table without `[conversion]` is allowed**: colours then change by starving only.
- The table has no effect on which conversions happen: those are decided as described under
  "Conversions", and never read the energy.

Written out by the code, each array is one line, the `[energy]` table comes after
`[conversion]`, and every conversion rule has its `gain`, `gain = 0.0` included. A rule set
without an energy table is written without any `gain`.

## Adaptation

A file with `format = 4` may have an `[adaptation]` table. With it, the simulation measures
its own clustering as it runs and shifts every weight by one common amount, the bias, to keep
the measurement inside a band. Without the table the weights never change, which is every rule
set of formats 1 to 3.

```toml
# Holds the share of clustered particles between the two ends of `clustered_fraction` by
# adding one bias to every weight while running. `every` is in steps; `integral_gain` is
# bias per second and per unit of error, `proportional_gain` bias per unit of error.
[adaptation]
clustered_fraction = [0.4, 0.6]
every = 20
integral_gain = 0.06
proportional_gain = 0.1
bias_limit = 2.0
```

- **All five keys are required.**
- **`clustered_fraction` is the band to hold, `[low, high]`.** It is named after the metric the
  runner reports: the share of particles that are in a cluster of at least 10, where particles
  closer than `0.75 * r_repel` are linked. `0 <= low < high <= 1`, and the array has exactly
  two numbers.
- **`every` is the number of steps between two readings**, an integer from 1 to 4294967295.
  There is no reading at step 0, and the weights change only at a reading. A reading costs
  time, so a small value slows the run.
- **The error is the middle of the band minus the reading.** Too few clustered particles give a
  positive error and raise the bias, so every colour pair attracts more; too many lower it.
  The controller aims at the middle, and does not stop acting inside the band.
- **`integral_gain` is bias per second of simulated time, per unit of error.** With `0.06`, an
  error of 0.5 moves the bias by 0.03 every second for as long as it lasts. These
  contributions add up. Because it is per second, changing `every` does not change its
  strength.
- **`proportional_gain` is bias per unit of error**, with no time in it. With `0.1`, an error
  of 0.5 adds 0.05 to the bias while the error lasts, and nothing once it is gone.
- **`bias_limit` bounds the bias to `[-bias_limit, bias_limit]`**, and the accumulated integral
  part to the same range. It is in `[0, 2]`: a bias of 2 already takes every weight to 1.
- **A weight in use is the authored weight plus the bias, clamped to `[-1, 1]`.** The bias is
  always added to the authored weight, so when it returns to 0 the authored matrix is back.
- **Both gains at `0` measure and never act,** in a run that starts with them. This is allowed,
  and is the control for a comparison. If they replace other gains during a run, the bias
  reached so far is held, not removed.
- The gains follow the rule of a parameter: finite, not negative, not subnormal. The ends of
  the band and `bias_limit` follow it too, besides their upper limits.
- **The weights in the file stay the authored ones.** `matrix` is what the author wrote, not
  what a run arrived at. A save made while a run is adapting contains the authored matrix and
  this table, and neither the adapted weights nor the bias. A simulation built from the saved
  file starts again from a bias of 0.

Written out by the code, the `[adaptation]` table comes last.

## Error messages

- **Rows and columns in error messages count from 0**, like the colours. `matrix row 1,
  column 2` is the third entry of the second row.
- A mistake in the TOML itself, a missing or unknown key, a duplicate key or a value of the
  wrong type is reported with its line and column and the offending line. A missing key is
  named; the line shown is the start of the table it belongs in.
- A value that is out of range is reported by its place: `matrix row R, column C` for a
  weight, the parameter's name for a parameter, `[conversion]:` followed by
  `conversion radius` or `conversion rule N` (and the key, where one key is at fault) for a
  conversion, and `[energy]:` followed by `energy`, the array's name and the colour for a
  value of the energy table. Rules count from 0. For the adaptation it is `[adaptation]:`
  followed by `adaptation` and the key. The two ends of `clustered_fraction` are called `low`
  and `high` there, and the message says which number of the array is meant.
- A `clustered_fraction` that does not have exactly two numbers is a type error with its line,
  and so is an `every` that is negative, written as `20.0` or above 4294967295. An `every` of
  `0` is a value out of range.
- A colour of a conversion rule that is negative, or too large to be an integer at all, is a
  type error with its line. Any other integer is compared with the number of colours and
  reported with its value, however large.
- When several things are wrong, one is reported. The checks run in this order:
  1. The TOML syntax, and the `format` key being present and an integer.
  2. The format version: anything but `1`, `2`, `3` or `4` is `unsupported format N`,
     whatever else is in the file.
  3. A `conversion` key in a `format = 1` file: the message says the table needs
     `format = 2`, whatever is inside the table. Then an `energy` key in a `format = 1` or
     `format = 2` file: the message says the table needs `format = 3`. Then an
     `adaptation` key in a file of format 1 to 3: the message says the table needs
     `format = 4`.
  4. The other keys: a missing key, an unknown key or table, or a value of the wrong type.
  5. A `gain` key in a conversion rule of a `format = 2` file, whatever its value: the
     message says the key needs `format = 3`.
  6. The number of matrix rows, which must be from 1 to 256.
  7. The matrix being square: the first row whose length is not the number of rows.
  8. The weights, reading row by row: the first one outside `[-1, 1]`.
  9. The parameters, in the order of the table above: the first one that is not allowed.
  10. The order of the radii.
  11. The energy arrays `initial`, `drain` and `starve_to`, in that order, each having one
      entry per colour.
  12. The energy values, colour by colour, and within one colour `initial` and then `drain`.
  13. The entries of `starve_to` against the number of colours, in order.
  14. The contact radius on its own: finite, not negative, not subnormal.
  15. The list of conversion rules being empty.
  16. The conversion rules in the order of the list, and within one rule: `from` equal to
      `to`, then the probability, then the gain, then a (`by`, `from`) pair that an earlier
      rule has.
  17. The colours of the conversion rules against the number of colours, in the order of the
      list, and within one rule `by`, `from`, `to`.
  18. The contact radius being above `r_attract`.
  19. A gain other than `0` in a file without an `[energy]` table: the first such rule.
  20. The adaptation: `low`, `high`, `every`, `integral_gain`, `proportional_gain` and
      `bias_limit`, in that order, and then `low` being below `high`.

  The row count comes before the square check, so 257 rows of one entry each are reported as
  too many rows and not as rows that need 257 entries.

## What is not in the file

World size, particle count, timestep, step count and seeds are settings of a run, not part of
a rule set. The same rule set is run under different settings (small and fast when searching,
full size for a final check), and the app has its own world size. They are given to the runner
and the app separately.

## Reading the runner's output

The runner (`gameofme-run`, in `crates/runner`) steps a rule file and prints metrics as JSON.
Two of the cluster metrics are easy to misread:

- `largest_cluster_fraction` is the largest connected group as a fraction of all particles,
  **even when that group is smaller than the minimum cluster size**. It can therefore be
  above 0 while `cluster_count` is 0: with a minimum cluster size of 10, 1,000 scattered
  particles whose largest chance group has 4 members give 0.004 and no clusters.
- `mean_cluster_size` is 0 when there are no clusters. It is not "undefined" or missing.

## Format version

`format` must be the integer `1`, `2`, `3` or `4`.

| Version | Adds |
|---|---|
| `1` | The name, the description, the matrix and `[params]`. |
| `2` | The optional `[conversion]` table. |
| `3` | The optional `[energy]` table, and the optional `gain` key of a conversion rule. |
| `4` | The optional `[adaptation]` table. |

- A `format = 2` file without a `[conversion]` table is read, and is the same rule set as the
  `format = 1` file with the same keys.
- A `[conversion]` table in a `format = 1` file is an error, and the message says that the
  `[conversion]` table needs `format = 2`. Change the `format` line to `2`.
- A `format = 3` file need not have an `[energy]` table or any `gain`. Without them it is the
  same rule set as the `format = 2` file with the same keys, and without `[conversion]` too,
  the same as the `format = 1` file.
- An `[energy]` table in a `format = 1` or `format = 2` file is an error, and the message
  says that the `[energy]` table needs `format = 3`. A `gain` key in a conversion rule of a
  `format = 2` file is an error in the same way, whatever its value, `0` included: the
  message says that the `gain` key needs `format = 3`. Change the `format` line to `3`.
  When a `format = 1` file has both tables, `[conversion]` is the one reported.
- A `format = 4` file need not have an `[adaptation]` table. Without it, it is the same rule
  set as the `format = 3` file with the same keys. An `[adaptation]` table in an older format
  is an error, and the message says that the table needs `format = 4`. When the file also has
  a `[conversion]` or `[energy]` table that its format does not have, that one is reported
  first.
- **A file is written in the lowest version that can express it.** `to_toml`, and so the
  app's save, writes `format = 4` for a rule set with an adaptation. Without one it writes
  `format = 3` for a rule set with an energy table, `format = 2` for one with conversions and
  no energy table, and `format = 1` for one with neither (`gameofme_rules::format_of` gives
  the version). A rule set without conversions, energy or adaptation
  therefore stays readable by every build, and a file read as format 2, 3 or 4 without the
  tables is written back as format 1. A `format = 3` file without `[energy]` whose rules say
  `gain = 0.0` is written back as format 2, without the key.
  `gameofme_rules::FORMAT_VERSION` is the newest version read, not the version written.
- Another integer (`0`, `5`) is rejected with `unsupported format N`. This is checked before
  the other keys, so a file in a newer format reports its version and not its first new key.
- A value that is not an integer (`1.0`, `1.5`), a string (`"1"`), a negative integer or one
  above 4294967295 is a type error, reported with its line like any other wrong type.
- `format` must be written before the first table header. A `format = 1` line after
  `[params]` belongs to the `params` table, so the file is reported as missing `format`.
- **What an older build says.** A build from before format 2 reads only `1`. Given a
  `format = 2` file, with or without the table, it stops with "unsupported format 2: the
  `format` key must be 1, the only version this build reads", and loads nothing from the
  file. It never reports `[conversion]` as an unknown key, because the version is checked
  first. A build from before format 3 reads `1` and `2`, and given a `format = 3` file it
  stops with "unsupported format 3: the `format` key must be 1 or 2, the versions this build
  reads". A build from before format 4 says "must be from 1 to 3" for a `format = 4` file.
  This build says "must be from 1 to 4".

**Extension policy.** Unknown keys and tables are errors, so a file that uses any new key or
table cannot be read by a build that does not know it. Therefore every addition to the
format, even an optional key or table, bumps `format`. A build reads the versions it knows
and reports `unsupported format N` for newer ones.
