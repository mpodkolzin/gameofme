//! Verifier checks of rule file format 3 (design 07, section 12.4): the `[energy]` table and
//! the `gain` key. Added by the verifier, through the public API only.
//!
//! The design's example is kept here as text copied from section 12.4, not built from the
//! writer, so that the reader is tested against what the design shows.

use std::path::{Path, PathBuf};

use gameofme_rules::{
    MAX_FILE_BYTES, RuleFile, RuleFileError, format_of, load, parse, render_numbered,
    save_numbered, to_toml,
};
use gameofme_sim::{Conversion, ConversionSet, EnergySet, Params, Rng, RuleSet, SimError};

/// Section 12.4's example, verbatim.
const EXAMPLE: &str = r#"# gameofme rule file. Format reference: rules/README.md
format = 3
name = "chain"
description = "Predator (0), prey (1), grass (2). Predators turn prey into predators and gain energy; a starving predator becomes grass; grass regrows into prey."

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
"#;

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("verifier-energy-files-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Every float of a rule set as bits, and its integers.
fn bits(rules: &RuleSet) -> (Vec<u32>, Vec<usize>) {
    let mut floats = Vec::new();
    let mut ints = vec![rules.colours()];
    for subject in 0..rules.colours() {
        for other in 0..rules.colours() {
            floats.push(rules.weight(subject as u8, other as u8).to_bits());
        }
    }
    let p = rules.params();
    for v in [
        p.r_repel,
        p.r_peak,
        p.r_attract,
        p.force_strength,
        p.friction,
        p.max_speed,
    ] {
        floats.push(v.to_bits());
    }
    if let Some(set) = rules.conversions() {
        floats.push(set.radius().to_bits());
        for r in set.rules() {
            ints.extend([r.by, r.from, r.to]);
            floats.extend([r.probability.to_bits(), r.gain.to_bits()]);
        }
    }
    ints.push(usize::MAX);
    if let Some(table) = rules.energy() {
        floats.extend(table.initial().iter().map(|v| v.to_bits()));
        floats.extend(table.drain().iter().map(|v| v.to_bits()));
        ints.extend(table.starve_to());
    }
    (floats, ints)
}

fn file(rules: RuleSet) -> RuleFile {
    RuleFile {
        name: "v".into(),
        description: "d".into(),
        rules,
    }
}

fn round_trip(rules: &RuleSet) -> String {
    let text = to_toml(&file(rules.clone()));
    let back = parse(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(bits(&back.rules), bits(rules), "{text}");
    assert_eq!(back.rules.energy().is_some(), rules.energy().is_some());
    assert_eq!(
        back.rules.conversions().is_some(),
        rules.conversions().is_some()
    );
    assert_eq!(to_toml(&back), text, "the second writing differs");
    text
}

#[test]
fn the_design_example_parses_to_the_values_it_shows_and_round_trips() {
    let parsed = parse(EXAMPLE).unwrap();
    assert_eq!(parsed.name, "chain");
    let rules = &parsed.rules;
    assert_eq!(rules.colours(), 3);
    let set = rules.conversions().unwrap();
    assert_eq!(set.radius(), 60.0);
    assert_eq!(
        set.rules(),
        &[Conversion {
            by: 0,
            from: 1,
            to: 0,
            probability: 0.008,
            gain: 1.5
        }]
    );
    let table = rules.energy().unwrap();
    assert_eq!(table.initial(), &[3.0, 0.0, 6.0]);
    assert_eq!(table.drain(), &[1.0, 0.0, 1.0]);
    assert_eq!(table.starve_to(), &[2, 1, 1]);
    assert_eq!(format_of(rules), 3);
    let text = round_trip(rules);
    assert!(text.contains("format = 3"), "{text}");
    assert!(text.contains("gain = 1.5"), "{text}");
}

/// Random rule sets whose floats are drawn from the whole range of valid bit patterns (any
/// normal non-negative number, and both zeros) survive the writer and the reader bit for bit.
#[test]
fn random_bit_patterns_round_trip_bit_for_bit() {
    let mut rng = Rng::new(0xF11E);
    // Any non-negative normal float, or one of the two zeros.
    let value = |rng: &mut Rng| -> f32 {
        match rng.next_below(8) {
            0 => 0.0,
            1 => -0.0,
            2 => f32::MAX,
            3 => f32::MIN_POSITIVE,
            _ => loop {
                let v = f32::from_bits(rng.next_u64() as u32 & 0x7FFF_FFFF);
                if v.is_normal() {
                    break v;
                }
            },
        }
    };
    let mut negative_zeros = 0;
    for case in 0..300 {
        let colours = 1 + rng.next_below(6) as usize;
        let base = RuleSet::random(colours, Params::default(), &mut rng).unwrap();
        let initial: Vec<f32> = (0..colours).map(|_| value(&mut rng)).collect();
        let drain: Vec<f32> = (0..colours).map(|_| value(&mut rng)).collect();
        let starve_to: Vec<usize> = (0..colours)
            .map(|_| rng.next_below(colours as u32) as usize)
            .collect();
        let mut rules = base
            .with_energy(Some(EnergySet::new(initial, drain, starve_to).unwrap()))
            .unwrap();
        if colours >= 2 && case % 3 != 0 {
            let mut list: Vec<Conversion> = Vec::new();
            for _ in 0..4 {
                let by = rng.next_below(colours as u32) as usize;
                let from = rng.next_below(colours as u32) as usize;
                if list.iter().any(|r| r.by == by && r.from == from) {
                    continue;
                }
                let gain = value(&mut rng);
                negative_zeros += usize::from(gain.to_bits() == (-0.0f32).to_bits());
                list.push(Conversion {
                    by,
                    from,
                    to: (from + 1) % colours,
                    probability: rng.next_f32(),
                    gain,
                });
            }
            rules = rules
                .with_conversions(Some(ConversionSet::new(40.0, list).unwrap()))
                .unwrap();
        }
        let text = round_trip(&rules);
        assert!(text.contains("format = 3"));
        // Through a save as well.
        let (_, saved) = render_numbered("v", 1, "d", &rules).unwrap();
        assert_eq!(bits(&parse(&saved).unwrap().rules), bits(&rules));
    }
    assert!(negative_zeros > 10, "{negative_zeros}");
}

/// A `-0.0` gain where there is no energy table. Section 12.3 says that without a table
/// "every gain's bits are zero", so the core refuses it and no rule set can lose a `-0.0`
/// by being written as format 2.
#[test]
fn a_negative_zero_gain_without_energy_cannot_be_lost_on_save() {
    let base = RuleSet::new(2, vec![0.0; 4], Params::default()).unwrap();
    let rule = Conversion {
        by: 0,
        from: 1,
        to: 0,
        probability: 0.5,
        gain: -0.0,
    };
    let set = ConversionSet::new(10.0, vec![rule]).unwrap();
    match base.with_conversions(Some(set.clone())) {
        Err(error) => {
            println!("core: {error}");
            assert!(
                matches!(error, SimError::GainWithoutEnergy { rule: 0, .. }),
                "{error:?}"
            );
        }
        Ok(rules) => {
            // If the core accepts it, the writer must not drop it silently.
            round_trip(&rules);
        }
    }
    // With a table it is kept, and removing the table is then refused.
    let table = EnergySet::new(vec![1.0, 1.0], vec![0.0, 0.0], vec![0, 1]).unwrap();
    let with = base
        .with_energy(Some(table))
        .unwrap()
        .with_conversions(Some(set))
        .unwrap();
    let text = round_trip(&with);
    assert!(text.contains("gain = -0.0"), "{text}");
    assert!(with.with_energy(None).is_err());

    // The same in a file: format 3, `gain = -0.0`, no [energy].
    let text = "format = 3\nname = \"x\"\nmatrix = [[0.0, 0.0], [0.0, 0.0]]\n[params]\nr_repel = 25.0\nr_peak = 50.0\nr_attract = 75.0\nforce_strength = 100.0\nfriction = 2.0\nmax_speed = 200.0\n[conversion]\nradius = 10.0\nrules = [{ by = 0, from = 1, to = 0, probability = 0.5, gain = -0.0 }]\n";
    match parse(text) {
        Err(error) => println!("file: {error}"),
        Ok(parsed) => {
            round_trip(&parsed.rules);
        }
    }
}

/// The example with one piece of text replaced.
fn example_with(from: &str, to: &str) -> String {
    assert!(EXAMPLE.contains(from), "{from}");
    EXAMPLE.replacen(from, to, 1)
}

fn message(text: &str) -> String {
    match parse(text) {
        Ok(_) => panic!("accepted:\n{text}"),
        Err(error) => {
            let line = error.one_line(Path::new("f.toml"));
            assert!(!line.contains('\n'), "{line:?}");
            error.to_string()
        }
    }
}

/// Each refusal names the table, the key or colour, and the value. The messages are printed
/// for a person to read; the assertions pin the parts a user needs to find the fault.
#[test]
fn refusals_name_the_table_the_key_and_the_value() {
    let cases: Vec<(&str, String, Vec<&str>)> = vec![
        (
            "format 2 with [energy]",
            example_with("format = 3", "format = 2").replacen(", gain = 1.5", "", 1),
            vec!["[energy]", "format = 3", "format = 2"],
        ),
        (
            "format 2 with gain and [energy]",
            example_with("format = 3", "format = 2"),
            vec!["[energy]", "format = 3", "format = 2"],
        ),
        (
            "format 1 with everything",
            example_with("format = 3", "format = 1"),
            vec!["[conversion]", "format = 2", "format = 1"],
        ),
        (
            "format 2 with gain only",
            example_with("format = 3", "format = 2")
                .split("# One entry per colour")
                .next()
                .unwrap()
                .to_owned(),
            vec!["`gain`", "format = 3", "format = 2"],
        ),
        (
            "format 5",
            example_with("format = 3", "format = 5"),
            vec!["5", "1 to 4"],
        ),
        (
            "gain without [energy]",
            EXAMPLE
                .split("# One entry per colour")
                .next()
                .unwrap()
                .to_owned(),
            vec!["[conversion]", "gain", "1.5", "[energy]"],
        ),
        (
            "initial too short",
            example_with("initial = [3.0, 0.0, 6.0]", "initial = [3.0, 0.0]"),
            vec!["[energy]", "initial", "2", "3"],
        ),
        (
            "drain too long",
            example_with("drain = [1.0, 0.0, 1.0]", "drain = [1.0, 0.0, 1.0, 1.0]"),
            vec!["[energy]", "drain", "4", "3"],
        ),
        (
            "starve_to empty",
            example_with("starve_to = [2, 1, 1]", "starve_to = []"),
            vec!["[energy]", "starve_to", "0", "3"],
        ),
        (
            "all three arrays of length 2",
            example_with("initial = [3.0, 0.0, 6.0]", "initial = [3.0, 0.0]")
                .replacen("drain = [1.0, 0.0, 1.0]", "drain = [1.0, 0.0]", 1)
                .replacen("starve_to = [2, 1, 1]", "starve_to = [1, 1]", 1),
            vec!["[energy]", "2", "3"],
        ),
        (
            "starve_to out of range",
            example_with("starve_to = [2, 1, 1]", "starve_to = [2, 3, 1]"),
            vec!["[energy]", "starve_to", "3", "colour 1"],
        ),
        (
            "starve_to negative",
            example_with("starve_to = [2, 1, 1]", "starve_to = [2, -1, 1]"),
            vec!["-1"],
        ),
        (
            "starve_to huge",
            example_with(
                "starve_to = [2, 1, 1]",
                "starve_to = [2, 9223372036854775807, 1]",
            ),
            vec!["[energy]", "starve_to", "9223372036854775807"],
        ),
        (
            "starve_to a float",
            example_with("starve_to = [2, 1, 1]", "starve_to = [2, 1.0, 1]"),
            vec!["starve_to"],
        ),
        (
            "initial nan",
            example_with("initial = [3.0, 0.0, 6.0]", "initial = [3.0, nan, 6.0]"),
            vec!["[energy]", "initial", "NaN", "colour 1"],
        ),
        (
            "initial negative",
            example_with("initial = [3.0, 0.0, 6.0]", "initial = [3.0, 0.0, -6.0]"),
            vec!["[energy]", "initial", "-6", "colour 2"],
        ),
        (
            "drain inf",
            example_with("drain = [1.0, 0.0, 1.0]", "drain = [inf, 0.0, 1.0]"),
            vec!["[energy]", "drain", "inf", "colour 0"],
        ),
        (
            "drain subnormal",
            example_with("drain = [1.0, 0.0, 1.0]", "drain = [1.0, 1e-40, 1.0]"),
            vec!["[energy]", "drain", "colour 1"],
        ),
        (
            "drain too large for f32",
            example_with("drain = [1.0, 0.0, 1.0]", "drain = [1.0, 1e39, 1.0]"),
            vec!["[energy]", "drain", "colour 1"],
        ),
        (
            "gain negative",
            example_with("gain = 1.5", "gain = -1.5"),
            vec!["[conversion]", "gain", "-1.5", "rule 0"],
        ),
        (
            "gain nan",
            example_with("gain = 1.5", "gain = nan"),
            vec!["[conversion]", "gain", "NaN"],
        ),
        (
            "gain a string",
            example_with("gain = 1.5", "gain = \"1.5\""),
            vec!["gain"],
        ),
        (
            "energy a bare array",
            EXAMPLE.split("[energy]").next().unwrap().replacen(
                "matrix = [",
                "energy = [1.0, 2.0, 3.0]\nmatrix = [",
                1,
            ),
            vec!["energy"],
        ),
        (
            "missing drain",
            example_with("drain = [1.0, 0.0, 1.0]\n", ""),
            vec!["drain"],
        ),
        (
            "unknown key",
            example_with(
                "starve_to = [2, 1, 1]",
                "starve_to = [2, 1, 1]\nmax = [1.0, 1.0, 1.0]",
            ),
            vec!["max"],
        ),
        (
            "the table twice",
            format!("{EXAMPLE}\n[energy]\ninitial = [1.0, 1.0, 1.0]\n"),
            vec!["energy"],
        ),
    ];
    let mut failures = Vec::new();
    for (label, text, needles) in &cases {
        let message = message(text);
        println!("{label}:\n    {}", message.replace('\n', "\n    "));
        for needle in needles {
            if !message.contains(needle) {
                failures.push(format!("{label}: no {needle:?} in {message:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Values at the edge of what is accepted load: an integer written for a float is a type
/// matter for the reader to decide, and is printed.
#[test]
fn edge_values_that_should_load_do() {
    for (label, text) in [
        (
            "gain 0 with energy",
            example_with("gain = 1.5", "gain = 0.0"),
        ),
        ("no gain key", example_with(", gain = 1.5", "")),
        (
            "gain f32::MAX",
            example_with("gain = 1.5", "gain = 3.4028235e38"),
        ),
        (
            "starve to itself",
            example_with("starve_to = [2, 1, 1]", "starve_to = [0, 1, 2]"),
        ),
        (
            "energy without conversions",
            EXAMPLE
                .split("# A particle of colour")
                .next()
                .unwrap()
                .to_owned()
                + "[energy]\ninitial = [3.0, 0.0, 6.0]\ndrain = [1.0, 0.0, 1.0]\nstarve_to = [2, 1, 1]\n",
        ),
        (
            "format 3 with neither table",
            EXAMPLE
                .split("# A particle of colour")
                .next()
                .unwrap()
                .to_owned(),
        ),
    ] {
        let parsed = parse(&text).unwrap_or_else(|e| panic!("{label}: {e}"));
        round_trip(&parsed.rules);
    }
    // Integers where floats are expected: report what the reader does.
    for text in [
        example_with("gain = 1.5", "gain = 2"),
        example_with("initial = [3.0, 0.0, 6.0]", "initial = [3, 0, 6]"),
    ] {
        match parse(&text) {
            Ok(_) => println!("an integer for a float: accepted"),
            Err(error) => println!("an integer for a float: {error}"),
        }
    }
}

/// A format 3 file of exactly the load limit loads, and one byte more is `TooLarge`; a save
/// of a rule set with energy obeys the same limit and writes nothing when refused.
#[test]
fn a_format_3_file_at_the_size_limit_loads_and_one_byte_more_does_not() {
    let dir = scratch("limit");
    std::fs::create_dir_all(&dir).unwrap();
    let rules = parse(EXAMPLE).unwrap().rules;
    for (extra, ok) in [(0u64, true), (1, false)] {
        let target = (MAX_FILE_BYTES + extra) as usize;
        let mut text = String::from(EXAMPLE);
        text.push_str("# ");
        text.push_str(&"x".repeat(target - text.len() - 1));
        text.push('\n');
        assert_eq!(text.len(), target);
        let path = dir.join(format!("pad{extra}.toml"));
        std::fs::write(&path, &text).unwrap();
        match load(&path) {
            Ok(loaded) => {
                assert!(ok, "a file over the limit loaded");
                assert_eq!(bits(&loaded.rules), bits(&rules));
            }
            Err(error) => {
                assert!(!ok, "{error}");
                assert!(matches!(error, RuleFileError::TooLarge { .. }), "{error}");
            }
        }
    }

    let (_, empty) = render_numbered("pad", 1, "x", &rules).unwrap();
    let at = "x".repeat(1 + MAX_FILE_BYTES as usize - empty.len());
    let (_, text) = render_numbered("pad", 1, &at, &rules).unwrap();
    assert_eq!(text.len() as u64, MAX_FILE_BYTES);
    let saved = save_numbered(&dir, "pad", &at, &rules).unwrap();
    assert_eq!(bits(&load(&saved).unwrap().rules), bits(&rules));
    let over = format!("{at}x");
    assert!(render_numbered("pad", 1, &over, &rules).is_err());
    let before = std::fs::read_dir(&dir).unwrap().count();
    assert!(save_numbered(&dir, "pad", &over, &rules).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 256-colour rule set with a full energy table and many gains round-trips and stays far
/// below the size limit.
#[test]
fn a_256_colour_table_with_gains_round_trips() {
    let colours = 256;
    let mut rng = Rng::new(256);
    let base = RuleSet::random(colours, Params::default(), &mut rng).unwrap();
    let table = EnergySet::new(
        (0..colours).map(|c| c as f32 * 0.37).collect(),
        (0..colours).map(|c| (c % 9) as f32 * 0.11).collect(),
        (0..colours).map(|c| (c * 7 + 3) % colours).collect(),
    )
    .unwrap();
    let list: Vec<Conversion> = (0..colours)
        .flat_map(|by| {
            (1..40).map(move |k| Conversion {
                by,
                from: (by + k) % colours,
                to: by,
                probability: 0.01 * k as f32,
                gain: by as f32 + k as f32 * 0.001,
            })
        })
        .collect();
    let rules = base
        .with_energy(Some(table))
        .unwrap()
        .with_conversions(Some(ConversionSet::new(30.0, list).unwrap()))
        .unwrap();
    let text = round_trip(&rules);
    println!("256 colours, 9,984 rules: {} bytes", text.len());
    assert!((text.len() as u64) < MAX_FILE_BYTES);
}
