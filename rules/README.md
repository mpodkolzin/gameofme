# Rule files

A rule file is one rule set: an interaction matrix and the six shared parameters, with a name
and a description. Files are TOML. They are read and written by `crates/rules`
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
never overwrites a file. The file's `name` key equals its file name without `.toml`
(`saved-rules/herds-001.toml` has `name = "herds-001"`). It is an ordinary rule file: load it
with `--rules`, or give it to the runner. `gameofme_rules::load_dir` lists the rule files of a
directory, which is how the app reads this library.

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
| `format` | yes | integer | The format version. Must be `1`; see "Format version". |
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

Any other key or table is an error, so a typo such as `frictoin` is reported and not ignored.
There are no defaults for the parameters: a file is a complete value.

A number may be written as an integer (`2` for `2.0`).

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

## Error messages

- **Rows and columns in error messages count from 0**, like the colours. `matrix row 1,
  column 2` is the third entry of the second row.
- A mistake in the TOML itself, a missing or unknown key, a duplicate key or a value of the
  wrong type is reported with its line and column and the offending line. A missing key is
  named; the line shown is the start of the table it belongs in.
- A value that is out of range is reported by its place: `matrix row R, column C` for a
  weight, the parameter's name for a parameter.
- When several things are wrong, one is reported. The checks run in this order:
  1. The TOML syntax, and the `format` key being present and an integer.
  2. The format version: anything but `1` is `unsupported format N`, whatever else is in the
     file.
  3. The other keys: a missing key, an unknown key or table, or a value of the wrong type.
  4. The number of matrix rows, which must be from 1 to 256.
  5. The matrix being square: the first row whose length is not the number of rows.
  6. The weights, reading row by row: the first one outside `[-1, 1]`.
  7. The parameters, in the order of the table above: the first one that is not allowed.
  8. The order of the radii.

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

`format` must be the integer `1`.

- Another integer (`0`, `2`) is rejected with `unsupported format N`. This is checked before
  the other keys, so a file in a newer format reports its version and not its first new key.
- A value that is not an integer (`1.0`, `1.5`), a string (`"1"`), a negative integer or one
  above 4294967295 is a type error, reported with its line like any other wrong type.
- `format` must be written before the first table header. A `format = 1` line after
  `[params]` belongs to the `params` table, so the file is reported as missing `format`.

**Extension policy.** Unknown keys and tables are errors, so a file that uses any new key or
table cannot be read by a build that does not know it. Therefore every addition to the
format, even an optional key or table, bumps `format`. A build reads the versions it knows
and reports `unsupported format N` for newer ones.
