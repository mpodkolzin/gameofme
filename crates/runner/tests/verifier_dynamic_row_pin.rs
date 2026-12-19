//! VERIFIER TEST for milestone 7, task 8. Added by the verifier, after mutation testing: no
//! fast test noticed the `cycle` row of `DYNAMIC` (in `tests/dynamic_library.rs`) being
//! loosened, given another run shape, or having its tuning and held-out seeds swapped. A
//! loosened limit still passes the full-size runs, so nothing at all noticed it. The `chain`
//! row (milestone 7, stage 2) was added to the pin by the implementer when the entry landed.
//!
//! The table is private to its test file, so this reads the source text: each row must be the
//! lines below, the defaults it relies on must be the ones `rules/LIBRARY.md` states, and
//! the `## cycle` and `## chain` sections must state the same limits. Whoever changes the box on
//! purpose changes this test and the index with it.

const SUITE: &str = include_str!("dynamic_library.rs");
const INDEX: &str = include_str!("../../../rules/LIBRARY.md");

/// The lines of the `DYNAMIC` table that are rows, comments left out.
fn rows() -> Vec<&'static str> {
    let start = SUITE
        .find("const DYNAMIC: &[DynamicTarget] = &[")
        .expect("the DYNAMIC table");
    let body = &SUITE[start..];
    let end = body.find("\n];").expect("the end of the DYNAMIC table");
    body[..end]
        .lines()
        .skip(1)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect()
}

#[test]
fn the_rows_are_the_boxes_the_index_states() {
    assert_eq!(
        rows(),
        [
            r#"entry("cycle", at_least(0.9), at_least(0.25), at_least(15.0)),"#,
            "DynamicTarget {",
            "shape: RunShape {",
            "steps: 12_000,",
            "..STANDARD_SHAPE",
            "},",
            "starved: Some((30_000.0, 38_000.0)),",
            r#"..entry("chain", at_least(0.9), at_least(0.2), at_least(11.0))"#,
            "},",
        ],
        "the rows of DYNAMIC changed: a changed box needs fresh held-out seeds (step 5 of \
         the suite's header) and a changed `## cycle` or `## chain` section in \
         rules/LIBRARY.md"
    );

    // What `entry` fills in, and the run the `chain` row changes one field of.
    for default in [
        "const STANDARD_SHAPE: RunShape = RunShape {\n    particles: 1000,\n    \
         world: (1600.0, 900.0),\n    steps: 6000,\n    burn_in: 1000,\n    \
         population_every: 10,\n};",
        "const TUNING_SEEDS: RangeInclusive<u64> = 1..=20;",
        "const HELD_OUT_SEEDS: RangeInclusive<u64> = 101..=120;",
        "        shape: STANDARD_SHAPE,\n        tuning_seeds: TUNING_SEEDS,\n        \
         held_out_seeds: HELD_OUT_SEEDS,",
    ] {
        assert!(SUITE.contains(default), "not found in the suite: {default}");
    }

    // The index states the same box and the same run.
    let section = INDEX
        .split("\n## ")
        .find(|section| section.starts_with("cycle\n"))
        .expect("the `## cycle` section of rules/LIBRARY.md");
    for stated in [
        "`survival_fraction` at least 0.9",
        "`min_amplitude` at least 0.25",
        "`min_cycles` at least 15",
        "1,000 particles in a 1600x900 world for 6,000 steps",
        "from step 1,000 on over a record every 10 steps",
        "Tuning seeds 1-20",
        "Held-out seeds 101-120",
    ] {
        assert!(
            section.contains(stated),
            "the `## cycle` section does not say: {stated}"
        );
    }

    // The same for `chain`, whose row sets its own run length and a `starved` range.
    let section = INDEX
        .split("\n## ")
        .find(|section| section.starts_with("chain\n"))
        .expect("the `## chain` section of rules/LIBRARY.md");
    for stated in [
        "`survival_fraction` at least 0.9",
        "`min_amplitude` at least 0.2,",
        "`min_cycles` at least 11 ",
        "`starved` from 30,000 to 38,000",
        "1,000 particles in a 1600x900 world for 12,000 steps",
        "from step 1,000 on over a record every 10 steps",
        "Tuning seeds 1-20",
        "Held-out seeds 101-120",
    ] {
        assert!(
            section.contains(stated),
            "the `## chain` section does not say: {stated}"
        );
    }
}
