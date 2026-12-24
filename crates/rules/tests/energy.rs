//! Format 3: the `[energy]` table and the `gain` key of a conversion rule, through the public
//! API.
//!
//! What is checked: which version is written, that the new table and key are refused under an
//! older `format` with a message that names the version, the shape of the table, that every
//! value error of the core reaches the user naming its table, that a rule set with energy
//! survives `to_toml`, `render_numbered`, `save_numbered` and `load_dir` bit for bit, and that
//! the text written for a rule set without energy is what it was before format 3 existed.

use std::error::Error as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use gameofme_rules::{
    FORMAT_VERSION, RuleFile, RuleFileError, format_of, load, load_dir, parse, render_numbered,
    save_numbered, to_toml,
};
use gameofme_sim::{Conversion, ConversionSet, EnergySet, Params, Rng, RuleSet, SimError};

/// The format 3 example of the design (`docs/design/07-dynamic-rules.md`, section 12.4), as
/// it is written there: without the comment the writer puts above the matrix.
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

/// The comment `to_toml` puts above every matrix.
const MATRIX_COMMENT: &str = "\
# matrix[subject][other]: the force on a particle of colour `subject` (the row)
# from a neighbour of colour `other` (the column). Positive attracts. Range [-1, 1].
# The number of rows is the number of colours; every row has that many entries.
";

const RULE: &str = "    { by = 0, from = 1, to = 0, probability = 0.008, gain = 1.5 },\n";
const CONVERSION_TABLE: &str = "[conversion]
radius = 60.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.008, gain = 1.5 },
]
";
const ENERGY_TABLE: &str = "[energy]
initial = [3.0, 0.0, 6.0]
drain = [1.0, 0.0, 1.0]
starve_to = [2, 1, 1]
";

/// The example with one piece of text replaced. Panics if the text is not there exactly once,
/// so a test cannot pass by editing nothing.
fn example_with(from: &str, to: &str) -> String {
    assert_eq!(EXAMPLE.matches(from).count(), 1, "{from:?} in the example");
    EXAMPLE.replacen(from, to, 1)
}

/// The same for two pieces of text.
fn example_with_both(first: (&str, &str), second: (&str, &str)) -> String {
    let text = example_with(first.0, first.1);
    assert_eq!(text.matches(second.0).count(), 1, "{:?}", second.0);
    text.replacen(second.0, second.1, 1)
}

/// What `to_toml` writes for the example: the same text with the writer's matrix comment.
fn example_as_written() -> String {
    example_with("matrix = [\n", &format!("{MATRIX_COMMENT}matrix = [\n"))
}

fn rule(by: usize, from: usize, to: usize, probability: f32, gain: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain,
    }
}

fn example_energy() -> EnergySet {
    EnergySet::new(vec![3.0, 0.0, 6.0], vec![1.0, 0.0, 1.0], vec![2, 1, 1]).unwrap()
}

/// A three-colour rule set with an all-zero matrix, default parameters, this energy table
/// and then these conversions, built in the order the core needs.
fn built(energy: Option<EnergySet>, conversions: Option<(f32, Vec<Conversion>)>) -> RuleSet {
    let rules = RuleSet::new(3, vec![0.0; 9], Params::default())
        .unwrap()
        .with_energy(energy)
        .unwrap();
    let conversions = conversions.map(|(radius, list)| ConversionSet::new(radius, list).unwrap());
    rules.with_conversions(conversions).unwrap()
}

fn example_rules() -> RuleSet {
    built(
        Some(example_energy()),
        Some((60.0, vec![rule(0, 1, 0, 0.008, 1.5)])),
    )
}

fn named(name: &str, rules: RuleSet) -> RuleFile {
    RuleFile {
        name: name.to_owned(),
        description: String::new(),
        rules,
    }
}

/// The 1-based line of the first line equal to `line`.
fn line_of(text: &str, line: &str) -> usize {
    1 + text
        .lines()
        .position(|l| l == line)
        .unwrap_or_else(|| panic!("no line {line:?}"))
}

/// The message of a failure reported by the TOML parser; checks it carries the line.
fn syntax_message(text: &str, line: usize) -> String {
    let error = parse(text).unwrap_err();
    assert!(matches!(error, RuleFileError::Syntax(_)), "{error:?}");
    let message = error.to_string();
    assert!(
        message.starts_with(&format!("TOML parse error at line {line}, column ")),
        "wanted line {line}: {message}"
    );
    message
}

/// The core's error behind a file that has the right shape, and the message the user sees.
fn invalid(text: &str) -> (SimError, String) {
    let error = parse(text).unwrap_err();
    let message = error.to_string();
    assert!(error.source().is_some(), "{error:?}");
    match error {
        RuleFileError::Invalid(inner) => (inner, message),
        other => panic!("{other:?}"),
    }
}

/// The colours of a conversion rule, and its probability and gain as bits.
type RuleBits = (usize, usize, usize, u32, u32);

/// Every number of a rule set as bits, and every colour of its conversion rules and of its
/// energy table, so `0.0` and `-0.0` are told apart, which `==` does not do.
#[derive(Debug, PartialEq)]
struct Bits {
    numbers: Vec<u32>,
    conversions: Option<(u32, Vec<RuleBits>)>,
    energy: Option<(Vec<u32>, Vec<u32>, Vec<usize>)>,
}

fn bits(rules: &RuleSet) -> Bits {
    let p = rules.params();
    let numbers = rules
        .matrix()
        .iter()
        .copied()
        .chain([
            p.r_repel,
            p.r_peak,
            p.r_attract,
            p.force_strength,
            p.friction,
            p.max_speed,
        ])
        .map(f32::to_bits)
        .collect();
    let conversions = rules.conversions().map(|set| {
        (
            set.radius().to_bits(),
            set.rules()
                .iter()
                .map(|r| {
                    (
                        r.by,
                        r.from,
                        r.to,
                        r.probability.to_bits(),
                        r.gain.to_bits(),
                    )
                })
                .collect(),
        )
    });
    let as_bits = |values: &[f32]| values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let energy = rules.energy().map(|set| {
        (
            as_bits(set.initial()),
            as_bits(set.drain()),
            set.starve_to().to_vec(),
        )
    });
    Bits {
        numbers,
        conversions,
        energy,
    }
}

fn assert_same(a: &RuleFile, b: &RuleFile) {
    assert_eq!(a, b);
    assert_eq!(bits(&a.rules), bits(&b.rules));
}

/// Both directions: the value survives the text, and the text survives the value.
fn assert_round_trips(file: &RuleFile) -> String {
    let text = to_toml(file);
    let back = parse(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
    assert_same(&back, file);
    assert_eq!(to_toml(&back), text);
    text
}

/// A directory of this test's own under Cargo's scratch directory, removed when dropped.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(name: &str) -> ScratchDir {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("energy-{name}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        ScratchDir(path)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------------------------------
// The example, and the version written
// ---------------------------------------------------------------------------------------

#[test]
fn the_design_example_loads_as_the_value_it_describes() {
    let file = parse(EXAMPLE).unwrap();
    assert_eq!(file.name, "chain");
    assert!(
        file.description
            .starts_with("Predator (0), prey (1), grass (2).")
    );
    assert_eq!(bits(&file.rules), bits(&example_rules()));
    assert_eq!(file.rules, example_rules());

    let energy = file.rules.energy().unwrap();
    assert_eq!(energy.initial(), [3.0, 0.0, 6.0]);
    assert_eq!(energy.drain(), [1.0, 0.0, 1.0]);
    assert_eq!(energy.starve_to(), [2, 1, 1]);
    let conversions = file.rules.conversions().unwrap();
    assert_eq!(conversions.radius(), 60.0);
    assert_eq!(conversions.rules(), [rule(0, 1, 0, 0.008, 1.5)]);
}

#[test]
fn the_design_example_is_written_as_the_design_shows_it() {
    let file = parse(EXAMPLE).unwrap();
    let written = to_toml(&file);
    assert_eq!(written, example_as_written());
    // The written text is a fixed point.
    assert_eq!(to_toml(&parse(&written).unwrap()), written);
    assert_same(&parse(&written).unwrap(), &file);
}

#[test]
fn format_version_is_4_and_the_next_one_is_unsupported() {
    assert_eq!(FORMAT_VERSION, 4);
    let error = parse(&example_with("format = 3\n", "format = 5\n")).unwrap_err();
    assert!(
        matches!(error, RuleFileError::UnsupportedFormat { found: 5 }),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "unsupported format 5: the `format` key must be from 1 to 4, the versions this build \
         reads"
    );
}

#[test]
fn the_version_written_is_the_lowest_that_can_express_the_value() {
    let plain = built(None, None);
    let converting = built(None, Some((60.0, vec![rule(0, 1, 0, 0.008, 0.0)])));
    let decaying = built(Some(example_energy()), None);
    let both = example_rules();
    for (rules, version) in [(plain, 1), (converting, 2), (decaying, 3), (both, 3)] {
        assert_eq!(format_of(&rules), version);
        let text = to_toml(&named("x", rules));
        assert_eq!(
            text.lines().nth(1),
            Some(format!("format = {version}").as_str()),
            "{text}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// What the writer emits
// ---------------------------------------------------------------------------------------

#[test]
fn gain_is_written_on_every_rule_with_energy_and_on_none_without() {
    let list = vec![
        rule(0, 1, 0, 0.5, 1.5),
        rule(1, 2, 1, 0.25, 0.0),
        rule(2, 0, 1, 1.0, 0.0),
    ];
    let with_energy = to_toml(&named(
        "x",
        built(Some(example_energy()), Some((20.0, list.clone()))),
    ));
    let rule_lines: Vec<&str> = with_energy
        .lines()
        .filter(|line| line.starts_with("    { by"))
        .collect();
    assert_eq!(
        rule_lines,
        [
            "    { by = 0, from = 1, to = 0, probability = 0.5, gain = 1.5 },",
            "    { by = 1, from = 2, to = 1, probability = 0.25, gain = 0.0 },",
            "    { by = 2, from = 0, to = 1, probability = 1.0, gain = 0.0 },",
        ]
    );
    assert!(with_energy.contains("`gain` is the energy the converter receives.\n[conversion]\n"));

    let zero_gains: Vec<Conversion> = list
        .iter()
        .map(|r| rule(r.by, r.from, r.to, r.probability, 0.0))
        .collect();
    let without = to_toml(&named("x", built(None, Some((20.0, zero_gains)))));
    assert!(!without.contains("gain"), "{without}");
    assert!(!without.contains("energy"), "{without}");
    assert!(without.contains("per pair; 1.0 is certain.\n[conversion]\n"));
}

#[test]
fn energy_without_conversions_is_written_and_read() {
    let file = named("decay", built(Some(example_energy()), None));
    let text = assert_round_trips(&file);
    assert!(!text.contains("[conversion]"), "{text}");
    assert!(!text.contains("gain"), "{text}");
    assert!(
        text.ends_with(
            "max_speed = 200.0\n\
             \n\
             # One entry per colour. A particle loses `drain` energy per second; at zero it \
             becomes\n\
             # `starve_to` with that colour's `initial` energy. A colour with drain 0 never \
             starves.\n\
             [energy]\n\
             initial = [3.0, 0.0, 6.0]\n\
             drain = [1.0, 0.0, 1.0]\n\
             starve_to = [2, 1, 1]\n"
        ),
        "{text}"
    );
}

// ---------------------------------------------------------------------------------------
// Round trips, bit for bit
// ---------------------------------------------------------------------------------------

#[test]
fn awkward_gains_and_energy_values_round_trip_bit_for_bit() {
    // Values whose shortest text needs care: a negative zero (allowed with an energy table),
    // the largest and the smallest normal numbers, and ones with nine significant digits.
    let awkward = [
        -0.0_f32,
        0.0,
        f32::MAX,
        f32::MIN_POSITIVE,
        0.1,
        1.0 / 3.0,
        16_777_217.0,
        0.123_456_79,
        1.5,
    ];
    for &value in &awkward {
        let energy =
            EnergySet::new(vec![value, 0.0, 6.0], vec![1.0, value, 0.0], vec![2, 0, 1]).unwrap();
        let rules = built(
            Some(energy),
            Some((
                60.0,
                vec![rule(0, 1, 0, 0.008, value), rule(1, 2, 0, 0.5, 0.0)],
            )),
        );
        let file = named("awkward", rules);
        let text = assert_round_trips(&file);
        let back = parse(&text).unwrap();
        let conversions = back.rules.conversions().unwrap();
        assert_eq!(conversions.rules()[0].gain.to_bits(), value.to_bits());
        let energy = back.rules.energy().unwrap();
        assert_eq!(energy.initial()[0].to_bits(), value.to_bits());
        assert_eq!(energy.drain()[1].to_bits(), value.to_bits());
    }
}

#[test]
fn random_rule_sets_with_energy_round_trip_bit_for_bit() {
    let mut rng = Rng::new(12_004);
    for case in 0..200 {
        let colours = 1 + rng.next_below(9) as usize;
        let base = RuleSet::random(colours, Params::default(), &mut rng).unwrap();
        // Raw bit patterns for the numbers, kept when the core accepts them.
        let value = |rng: &mut Rng| loop {
            let candidate = f32::from_bits(rng.next_u64() as u32);
            let allowed = candidate.is_finite() && (candidate == 0.0 || candidate.is_normal());
            if allowed && (candidate >= 0.0) {
                return candidate;
            }
        };
        let initial: Vec<f32> = (0..colours).map(|_| value(&mut rng)).collect();
        let drain: Vec<f32> = (0..colours).map(|_| value(&mut rng)).collect();
        let starve_to: Vec<usize> = (0..colours)
            .map(|_| rng.next_below(colours as u32) as usize)
            .collect();
        let mut rules = base
            .with_energy(Some(EnergySet::new(initial, drain, starve_to).unwrap()))
            .unwrap();

        // Up to one rule per (by, from) pair, with `to` different from `from`.
        let mut list = Vec::new();
        if colours > 1 {
            for by in 0..colours {
                for from in 0..colours {
                    if rng.next_below(3) == 0 {
                        let to = (from + 1 + rng.next_below(colours as u32 - 1) as usize) % colours;
                        list.push(rule(by, from, to, rng.next_f32(), value(&mut rng)));
                    }
                }
            }
        }
        if !list.is_empty() {
            let set = ConversionSet::new(rng.next_f32() * 75.0, list).unwrap();
            rules = rules.with_conversions(Some(set)).unwrap();
        }
        let file = RuleFile {
            name: format!("random-{case}"),
            description: "a \"quoted\" line\nand a second".to_owned(),
            rules,
        };
        let text = assert_round_trips(&file);
        assert!(
            text.starts_with(
                "# gameofme rule file. Format reference: rules/README.md\nformat = 3\n"
            )
        );
    }
}

#[test]
fn a_256_colour_energy_table_round_trips() {
    let colours = RuleSet::MAX_COLOURS;
    let initial: Vec<f32> = (0..colours).map(|c| c as f32 * 0.25).collect();
    let drain: Vec<f32> = (0..colours).map(|c| (c % 3) as f32).collect();
    let starve_to: Vec<usize> = (0..colours).map(|c| (c + 1) % colours).collect();
    let rules = RuleSet::random(colours, Params::default(), &mut Rng::new(256))
        .unwrap()
        .with_energy(Some(EnergySet::new(initial, drain, starve_to).unwrap()))
        .unwrap()
        .with_conversions(Some(
            ConversionSet::new(10.0, vec![rule(255, 0, 255, 0.5, 2.0)]).unwrap(),
        ))
        .unwrap();
    let text = assert_round_trips(&named("wide", rules));
    // One line per array, whatever the number of colours.
    for key in ["initial", "drain", "starve_to"] {
        let line = text
            .lines()
            .find(|line| line.starts_with(&format!("{key} = [")))
            .unwrap();
        assert_eq!(line.matches(", ").count(), colours - 1, "{key}");
    }
}

// ---------------------------------------------------------------------------------------
// The table and the key under an older format
// ---------------------------------------------------------------------------------------

#[test]
fn an_energy_table_in_an_older_format_names_the_version_it_needs() {
    // Format 2 with both tables: `[conversion]` is allowed, `[energy]` is not.
    let error = parse(&example_with("format = 3\n", "format = 2\n")).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::TableNeedsFormat {
                table: "energy",
                needs: 3,
                found: 2
            }
        ),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "the [energy] table needs `format = 3`, and this file declares `format = 2`; change \
         the `format` key to 3"
    );
    assert_eq!(
        error.one_line(Path::new("dir/chain.toml")),
        "dir/chain.toml: the [energy] table needs `format = 3`, and this file declares \
         `format = 2`; change the `format` key to 3"
    );

    // Format 1 and format 2 with the energy table alone.
    for found in [1_u32, 2] {
        let text = example_with_both(
            ("format = 3\n", &format!("format = {found}\n")),
            (CONVERSION_TABLE, ""),
        );
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::TableNeedsFormat { table: "energy", needs: 3, found: f } if f == found
            ),
            "{error:?}"
        );
    }
}

#[test]
fn the_tables_are_probed_in_order_so_format_1_reports_the_conversion_table_first() {
    let error = parse(&example_with("format = 3\n", "format = 1\n")).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::TableNeedsFormat {
                table: "conversion",
                needs: 2,
                found: 1
            }
        ),
        "{error:?}"
    );
    // The same with the energy table written first in the file: the order is the list's, not
    // the file's.
    let swapped = example_with_both(
        (ENERGY_TABLE, ""),
        (
            "# A particle of colour",
            &format!("{ENERGY_TABLE}\n# A particle of colour"),
        ),
    );
    assert!(swapped.find("[energy]").unwrap() < swapped.find("[conversion]").unwrap());
    assert_same(&parse(&swapped).unwrap(), &parse(EXAMPLE).unwrap());
    let error = parse(&swapped.replacen("format = 3\n", "format = 1\n", 1)).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::TableNeedsFormat {
                table: "conversion",
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn an_energy_key_in_an_older_format_is_refused_whatever_it_holds() {
    // The version is reported before anything inside the table, even a value that is not a
    // table at all, an unknown key or a missing one.
    let broken = [
        "energy = 3\n".to_owned(),
        "energy = [[3.0], [1.0], [0]]\n".to_owned(),
        "energy = { nonsense = true }\n".to_owned(),
    ];
    for line in broken {
        let text = example_with_both(
            ("format = 3\n", &format!("format = 2\n{line}")),
            (ENERGY_TABLE, ""),
        );
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::TableNeedsFormat {
                    table: "energy",
                    needs: 3,
                    found: 2
                }
            ),
            "{line:?}: {error:?}"
        );
    }
}

#[test]
fn a_gain_key_in_format_2_names_the_version_it_needs() {
    // Format 2 with the conversion table only, so nothing else is wrong with the file.
    let format_2 = example_with_both(("format = 3\n", "format = 2\n"), (ENERGY_TABLE, ""));
    for value in ["1.5", "0.0", "0", "-0.0"] {
        let text = format_2.replacen("gain = 1.5", &format!("gain = {value}"), 1);
        let error = parse(&text).unwrap_err();
        assert!(
            matches!(
                error,
                RuleFileError::KeyNeedsFormat {
                    key: "gain",
                    needs: 3,
                    found: 2
                }
            ),
            "gain = {value}: {error:?}"
        );
        assert_eq!(
            error.to_string(),
            "the `gain` key of a conversion rule needs `format = 3`, and this file declares \
             `format = 2`; change the `format` key to 3"
        );
        assert!(error.source().is_none());
        assert_eq!(
            error.one_line(Path::new("a.toml")),
            format!("a.toml: {error}")
        );
    }
    // Without the key the same file loads, and following the advice makes the original load
    // as far as the core, which wants an energy table for a gain that is not zero.
    let without = format_2.replacen(", gain = 1.5", "", 1);
    assert_eq!(format_of(&parse(&without).unwrap().rules), 2);
    let (inner, _) = invalid(&format_2.replacen("format = 2\n", "format = 3\n", 1));
    assert_eq!(
        inner,
        SimError::GainWithoutEnergy {
            rule: 0,
            value: 1.5
        }
    );
}

#[test]
fn a_gain_on_a_later_rule_is_found_too() {
    let rules = "    { by = 0, from = 1, to = 0, probability = 0.008 },\n\
         \x20   { by = 1, from = 2, to = 1, probability = 0.2 },\n\
         \x20   { by = 2, from = 0, to = 2, probability = 0.2, gain = 0.5 },\n";
    let text = example_with_both(("format = 3\n", "format = 2\n"), (ENERGY_TABLE, ""))
        .replacen(RULE, rules, 1);
    assert!(text.contains("gain = 0.5"));
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::KeyNeedsFormat {
                key: "gain",
                needs: 3,
                found: 2
            }
        ),
        "{error:?}"
    );
}

#[test]
fn in_format_1_the_table_is_reported_before_the_gain_inside_it() {
    let text = example_with_both(("format = 3\n", "format = 1\n"), (ENERGY_TABLE, ""));
    let error = parse(&text).unwrap_err();
    assert!(
        matches!(
            error,
            RuleFileError::TableNeedsFormat {
                table: "conversion",
                needs: 2,
                found: 1
            }
        ),
        "{error:?}"
    );
}

#[test]
fn a_gain_of_the_wrong_type_is_a_type_error_before_the_version_check() {
    // The key is looked for after the strict pass, so its type is checked first.
    let bad = "    { by = 0, from = 1, to = 0, probability = 0.008, gain = \"much\" },";
    let text = example_with_both(("format = 3\n", "format = 2\n"), (ENERGY_TABLE, "")).replacen(
        RULE,
        &format!("{bad}\n"),
        1,
    );
    let message = syntax_message(&text, line_of(&text, bad));
    assert!(message.contains("invalid type: string"), "{message}");
}

// ---------------------------------------------------------------------------------------
// Format 3 without the table or the key
// ---------------------------------------------------------------------------------------

#[test]
fn format_3_without_either_table_is_the_format_1_rule_set() {
    let text = example_with_both((CONVERSION_TABLE, ""), (ENERGY_TABLE, ""));
    let three = parse(&text).unwrap();
    let one = parse(&text.replacen("format = 3\n", "format = 1\n", 1)).unwrap();
    assert_same(&three, &one);
    assert!(three.rules.conversions().is_none());
    assert!(three.rules.energy().is_none());
    // Written back in the lowest version.
    assert_eq!(format_of(&three.rules), 1);
    assert!(to_toml(&three).contains("\nformat = 1\n"));
}

#[test]
fn format_3_without_the_energy_table_is_the_format_2_rule_set() {
    let text = example_with_both((ENERGY_TABLE, ""), (", gain = 1.5", ""));
    let three = parse(&text).unwrap();
    let two = parse(&text.replacen("format = 3\n", "format = 2\n", 1)).unwrap();
    assert_same(&three, &two);
    assert!(three.rules.energy().is_none());
    assert_eq!(
        three.rules.conversions().unwrap().rules()[0].gain.to_bits(),
        0
    );
    assert_eq!(format_of(&three.rules), 2);
    let written = to_toml(&three);
    assert!(written.contains("\nformat = 2\n"), "{written}");
    assert!(!written.contains("gain ="), "{written}");
}

#[test]
fn a_gain_of_zero_without_the_energy_table_loads_and_is_not_written_back() {
    let text = example_with_both((ENERGY_TABLE, ""), ("gain = 1.5", "gain = 0.0"));
    let file = parse(&text).unwrap();
    assert_eq!(
        file.rules.conversions().unwrap().rules()[0].gain.to_bits(),
        0
    );
    let written = to_toml(&file);
    assert!(written.contains("\nformat = 2\n"), "{written}");
    assert!(!written.contains("gain ="), "{written}");
    assert_same(&parse(&written).unwrap(), &file);
}

#[test]
fn a_gain_left_out_is_zero_and_is_written_with_the_energy_table() {
    let text = example_with(", gain = 1.5", "");
    let file = parse(&text).unwrap();
    assert_eq!(
        file.rules.conversions().unwrap().rules()[0].gain.to_bits(),
        0
    );
    assert!(file.rules.energy().is_some());
    let written = assert_round_trips(&file);
    assert!(
        written.contains("    { by = 0, from = 1, to = 0, probability = 0.008, gain = 0.0 },\n"),
        "{written}"
    );
}

#[test]
fn a_gain_without_the_energy_table_is_refused_by_the_core() {
    for (written, value) in [("1.5", 1.5_f32), ("-0.0", -0.0)] {
        let text = example_with_both(
            (ENERGY_TABLE, ""),
            ("gain = 1.5", &format!("gain = {written}")),
        );
        let (inner, message) = invalid(&text);
        match inner {
            SimError::GainWithoutEnergy { rule: 0, value: v } => {
                assert_eq!(v.to_bits(), value.to_bits());
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            message,
            format!(
                "[conversion]: conversion rule 0: gain is {written}, but the rule set has no \
                 energy table; without one every gain must be 0.0; add an [energy] table, or \
                 leave `gain` out"
            )
        );
    }
}

// ---------------------------------------------------------------------------------------
// The shape of the table
// ---------------------------------------------------------------------------------------

#[test]
fn an_array_of_the_wrong_length_is_refused_and_named() {
    let cases = [
        (
            "initial = [3.0, 0.0, 6.0]\n",
            "initial = [3.0, 0.0]\n",
            "initial",
            2,
        ),
        (
            "drain = [1.0, 0.0, 1.0]\n",
            "drain = [1.0, 0.0, 1.0, 0.0]\n",
            "drain",
            4,
        ),
        (
            "starve_to = [2, 1, 1]\n",
            "starve_to = []\n",
            "starve_to",
            0,
        ),
    ];
    for (from, to, field, len) in cases {
        let (inner, message) = invalid(&example_with(from, to));
        assert_eq!(
            inner,
            SimError::InvalidEnergyLength {
                field,
                len,
                expected: 3
            }
        );
        assert_eq!(
            message,
            format!("[energy]: energy {field} holds {len} entries; it must hold 3, one per colour")
        );
    }
}

#[test]
fn every_array_is_measured_against_the_number_of_colours() {
    // All three have four entries and so agree with each other; the matrix has three rows.
    let text = example_with(
        ENERGY_TABLE,
        "[energy]\ninitial = [3.0, 0.0, 6.0, 1.0]\ndrain = [1.0, 0.0, 1.0, 1.0]\n\
         starve_to = [2, 1, 1, 0]\n",
    );
    let (inner, _) = invalid(&text);
    assert_eq!(
        inner,
        SimError::InvalidEnergyLength {
            field: "initial",
            len: 4,
            expected: 3
        }
    );
    // `initial` alone is right: the message is about `drain`, and the number it asks for is
    // the colour count.
    let text = example_with(
        ENERGY_TABLE,
        "[energy]\ninitial = [3.0, 0.0, 6.0]\ndrain = [1.0]\nstarve_to = [2]\n",
    );
    let (inner, message) = invalid(&text);
    assert_eq!(
        inner,
        SimError::InvalidEnergyLength {
            field: "drain",
            len: 1,
            expected: 3
        }
    );
    assert_eq!(
        message,
        "[energy]: energy drain holds 1 entries; it must hold 3, one per colour"
    );
}

#[test]
fn an_energy_table_given_as_a_bare_array_is_refused() {
    // A derived struct would read an array as its fields in order. The key has to come
    // before the first table header to be a top-level key.
    let bare = "energy = [[3.0, 0.0, 6.0], [1.0, 0.0, 1.0], [2, 1, 1]]";
    let text = example_with_both(
        ("format = 3\n", &format!("format = 3\n{bare}\n")),
        (ENERGY_TABLE, ""),
    );
    let message = syntax_message(&text, line_of(&text, bare));
    assert!(message.contains("expected a table"), "{message}");

    // An array of tables is an array too.
    let text = example_with("[energy]\n", "[[energy]]\n");
    let error = parse(&text).unwrap_err();
    assert!(matches!(error, RuleFileError::Syntax(_)), "{error:?}");
    assert!(error.to_string().contains("expected a table"), "{error}");

    // An inline table is a table, and loads as the same value.
    let inline =
        "energy = { initial = [3.0, 0.0, 6.0], drain = [1.0, 0.0, 1.0], starve_to = [2, 1, 1] }";
    let text = example_with_both(
        ("format = 3\n", &format!("format = 3\n{inline}\n")),
        (ENERGY_TABLE, ""),
    );
    assert_same(&parse(&text).unwrap(), &parse(EXAMPLE).unwrap());
}

#[test]
fn each_key_of_the_energy_table_is_required() {
    let table = line_of(EXAMPLE, "[energy]");
    for (line, key) in [
        ("initial = [3.0, 0.0, 6.0]\n", "initial"),
        ("drain = [1.0, 0.0, 1.0]\n", "drain"),
        ("starve_to = [2, 1, 1]\n", "starve_to"),
    ] {
        let message = syntax_message(&example_with(line, ""), table);
        assert!(
            message.contains(&format!("missing field `{key}`")),
            "{message}"
        );
    }
}

#[test]
fn an_unknown_key_in_the_energy_table_is_reported_with_its_line() {
    let text = example_with(
        "starve_to = [2, 1, 1]\n",
        "starve_to = [2, 1, 1]\nmax = [9.0, 9.0, 9.0]\n",
    );
    let message = syntax_message(&text, line_of(&text, "max = [9.0, 9.0, 9.0]"));
    assert!(message.contains("unknown field `max`"), "{message}");
    for key in ["`initial`", "`drain`", "`starve_to`"] {
        assert!(message.contains(key), "lists the valid keys: {message}");
    }
}

#[test]
fn values_of_the_wrong_type_in_the_energy_table_are_type_errors() {
    let cases = [
        // Not an array.
        ("initial = [3.0, 0.0, 6.0]\n", "initial = 3.0"),
        ("drain = [1.0, 0.0, 1.0]\n", "drain = \"slow\""),
        // Colours are integers, not negative.
        ("starve_to = [2, 1, 1]\n", "starve_to = [2.0, 1.0, 1.0]"),
        ("starve_to = [2, 1, 1]\n", "starve_to = [2, -1, 1]"),
        ("initial = [3.0, 0.0, 6.0]\n", "initial = [3.0, true, 6.0]"),
    ];
    for (from, to) in cases {
        let text = example_with(from, &format!("{to}\n"));
        let message = syntax_message(&text, line_of(&text, to));
        assert!(message.contains("invalid"), "{to}: {message}");
    }
    // An integer is read as a number, as everywhere else.
    let text = example_with_both(
        ("initial = [3.0, 0.0, 6.0]\n", "initial = [3, 0, 6]\n"),
        ("gain = 1.5", "gain = 2"),
    );
    let file = parse(&text).unwrap();
    assert_eq!(file.rules.energy().unwrap().initial(), [3.0, 0.0, 6.0]);
    assert_eq!(file.rules.conversions().unwrap().rules()[0].gain, 2.0);
}

// ---------------------------------------------------------------------------------------
// Value errors of the core, and the order of the checks
// ---------------------------------------------------------------------------------------

#[test]
fn energy_values_the_core_rejects_are_reported_under_the_energy_table() {
    let (inner, message) = invalid(&example_with(
        "initial = [3.0, 0.0, 6.0]\n",
        "initial = [3.0, 0.0, -1.0]\n",
    ));
    assert_eq!(
        inner,
        SimError::InvalidEnergyValue {
            field: "initial",
            colour: 2,
            value: -1.0
        }
    );
    assert_eq!(
        message,
        "[energy]: energy initial of colour 2 is -1.0; it must be finite, not negative and \
         not subnormal"
    );

    for (written, shown) in [
        ("nan", "NaN"),
        ("inf", "inf"),
        ("1e300", "inf"),
        ("1e-40", "1e-40"),
    ] {
        let (inner, message) = invalid(&example_with(
            "drain = [1.0, 0.0, 1.0]\n",
            &format!("drain = [1.0, {written}, 1.0]\n"),
        ));
        assert!(
            matches!(
                inner,
                SimError::InvalidEnergyValue {
                    field: "drain",
                    colour: 1,
                    ..
                }
            ),
            "{inner:?}"
        );
        assert!(
            message.starts_with(&format!("[energy]: energy drain of colour 1 is {shown}; ")),
            "{message}"
        );
    }

    let (inner, message) = invalid(&example_with(
        "starve_to = [2, 1, 1]\n",
        "starve_to = [3, 1, 1]\n",
    ));
    assert_eq!(
        inner,
        SimError::StarveColourOutOfRange {
            colour: 0,
            value: 3,
            colours: 3
        }
    );
    assert_eq!(
        message,
        "[energy]: energy starve_to of colour 0 is 3; with 3 colours it must be below 3 \
         (colours count from 0)"
    );
}

#[test]
fn a_gain_the_core_rejects_is_reported_under_the_conversion_table() {
    let (inner, message) = invalid(&example_with("gain = 1.5", "gain = -1.5"));
    assert_eq!(
        inner,
        SimError::InvalidGain {
            rule: 0,
            value: -1.5
        }
    );
    assert_eq!(
        message,
        "[conversion]: conversion rule 0: gain is -1.5; it must be finite, not negative and \
         not subnormal"
    );
    for written in ["nan", "inf", "1e-40"] {
        let (inner, message) = invalid(&example_with("gain = 1.5", &format!("gain = {written}")));
        assert!(
            matches!(inner, SimError::InvalidGain { rule: 0, .. }),
            "{inner:?}"
        );
        assert!(message.starts_with("[conversion]: conversion rule 0: gain is "));
    }
    // The largest number is a legal gain.
    let file = parse(&example_with("gain = 1.5", "gain = 3.4028235e38")).unwrap();
    assert_eq!(file.rules.conversions().unwrap().rules()[0].gain, f32::MAX);
}

#[test]
fn the_energy_table_is_checked_after_the_parameters_and_before_the_conversions() {
    // A bad parameter and a bad energy value: the parameter.
    let text = example_with_both(
        ("friction = 2.0\n", "friction = -2.0\n"),
        ("drain = [1.0, 0.0, 1.0]\n", "drain = [-1.0, 0.0, 1.0]\n"),
    );
    let (inner, _) = invalid(&text);
    assert!(matches!(inner, SimError::InvalidParam { .. }), "{inner:?}");

    // A bad energy value and a bad conversion: the energy value.
    let text = example_with_both(
        ("drain = [1.0, 0.0, 1.0]\n", "drain = [-1.0, 0.0, 1.0]\n"),
        ("probability = 0.008", "probability = 2.0"),
    );
    let (inner, _) = invalid(&text);
    assert!(
        matches!(inner, SimError::InvalidEnergyValue { .. }),
        "{inner:?}"
    );

    // A `starve_to` out of range and a bad gain: the energy table again.
    let text = example_with_both(
        ("starve_to = [2, 1, 1]\n", "starve_to = [2, 1, 7]\n"),
        ("gain = 1.5", "gain = -1.0"),
    );
    let (inner, _) = invalid(&text);
    assert!(
        matches!(inner, SimError::StarveColourOutOfRange { colour: 2, .. }),
        "{inner:?}"
    );

    // A wrong length and a bad value in the same table: the length.
    let text = example_with_both(
        (
            "initial = [3.0, 0.0, 6.0]\n",
            "initial = [-3.0, 0.0, 6.0]\n",
        ),
        ("starve_to = [2, 1, 1]\n", "starve_to = [2, 1]\n"),
    );
    let (inner, _) = invalid(&text);
    assert!(
        matches!(
            inner,
            SimError::InvalidEnergyLength {
                field: "starve_to",
                ..
            }
        ),
        "{inner:?}"
    );

    // Within a rule, the probability comes before the gain.
    let text = example_with_both(
        ("probability = 0.008", "probability = 2.0"),
        ("gain = 1.5", "gain = -1.0"),
    );
    let (inner, _) = invalid(&text);
    assert!(
        matches!(inner, SimError::InvalidProbability { .. }),
        "{inner:?}"
    );
}

// ---------------------------------------------------------------------------------------
// Saving and listing
// ---------------------------------------------------------------------------------------

#[test]
fn render_numbered_carries_the_energy_table_and_the_gains() {
    let (file_name, text) = render_numbered("chain", 7, "kept", &example_rules()).unwrap();
    assert_eq!(file_name, "chain-007.toml");
    assert!(text.contains("\nformat = 3\n"), "{text}");
    let back = parse(&text).unwrap();
    assert_eq!(back.name, "chain-007");
    assert_eq!(back.description, "kept");
    assert_eq!(bits(&back.rules), bits(&example_rules()));
}

#[test]
fn a_negative_zero_gain_or_energy_value_survives_a_save() {
    // `==` calls 0.0 and -0.0 equal, so only a comparison of bits sees a sign that was lost.
    let energy = EnergySet::new(vec![-0.0, 0.0, 6.0], vec![1.0, -0.0, 1.0], vec![2, 1, 1]).unwrap();
    let rules = built(Some(energy), Some((60.0, vec![rule(0, 1, 0, 0.008, -0.0)])));
    let (_, text) = render_numbered("zero", 1, "", &rules).unwrap();
    assert!(text.contains("gain = -0.0 }"), "{text}");
    assert!(text.contains("initial = [-0.0, 0.0, 6.0]\n"), "{text}");
    assert!(text.contains("drain = [1.0, -0.0, 1.0]\n"), "{text}");
    assert_eq!(bits(&parse(&text).unwrap().rules), bits(&rules));

    let dir = ScratchDir::new("negative-zero");
    let path = save_numbered(&dir.0, "zero", "", &rules).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(bits(&load(&path).unwrap().rules), bits(&rules));
}

#[test]
fn save_numbered_and_load_dir_keep_a_rule_set_with_energy() {
    let dir = ScratchDir::new("save-and-list");
    let decaying = built(Some(example_energy()), None);
    let first = save_numbered(&dir.0, "chain", "one", &example_rules()).unwrap();
    let second = save_numbered(&dir.0, "chain", "two", &decaying).unwrap();
    assert_eq!(first, dir.0.join("chain-001.toml"));
    assert_eq!(second, dir.0.join("chain-002.toml"));
    // The example under format 2 fails on its own and does not stop the listing.
    fs::write(
        dir.0.join("old.toml"),
        example_with("format = 3\n", "format = 2\n"),
    )
    .unwrap();

    let entries = load_dir(&dir.0).unwrap();
    assert_eq!(entries.len(), 3);
    let loaded = |index: usize| entries[index].1.as_ref().unwrap();
    assert_eq!(bits(&loaded(0).rules), bits(&example_rules()));
    assert_eq!(bits(&loaded(1).rules), bits(&decaying));
    assert_eq!(format_of(&loaded(0).rules), 3);
    assert_eq!(format_of(&loaded(1).rules), 3);
    assert!(
        matches!(
            entries[2].1,
            Err(RuleFileError::TableNeedsFormat {
                table: "energy",
                ..
            })
        ),
        "{:?}",
        entries[2].1
    );
    // A save never overwrites, with energy as without.
    let third = save_numbered(&dir.0, "chain", "three", &example_rules()).unwrap();
    assert_eq!(third, dir.0.join("chain-003.toml"));
    assert_eq!(
        fs::read_to_string(&first).unwrap(),
        render_numbered("chain", 1, "one", &example_rules())
            .unwrap()
            .1
    );
}

#[test]
fn render_numbered_still_refuses_bad_arguments_with_energy() {
    let error = render_numbered("Chain", 1, "", &example_rules()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

// ---------------------------------------------------------------------------------------
// Files without energy are written as before format 3
// ---------------------------------------------------------------------------------------

/// The text `to_toml` gave for each file of `rules/`, recorded with the build from before
/// format 3 (2026-12-18): `tests/fixtures/written_before_format_3/<file name>`.
fn recorded() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/written_before_format_3");
    let mut texts: Vec<(String, String)> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                fs::read_to_string(entry.path()).unwrap(),
            )
        })
        .collect();
    texts.sort();
    texts
}

#[test]
fn the_writer_gives_the_recorded_text_for_every_recorded_rule_set() {
    let recorded = recorded();
    let names: Vec<&str> = recorded.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "archipelago.toml",
            "boil.toml",
            "chasers.toml",
            "continents.toml",
            "cycle.toml",
            "drifters.toml",
            "droplets.toml",
            "frost.toml",
            "herds.toml",
            "hot-gas.toml",
            "sample.toml",
        ]
    );
    // Each recorded text is a rule file; reading it and writing it must give its own bytes.
    for (name, text) in &recorded {
        let file = parse(text).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(file.rules.energy().is_none(), "{name}");
        assert_eq!(&to_toml(&file), text, "{name}");
        let version = if name == "cycle.toml" { 2 } else { 1 };
        assert_eq!(format_of(&file.rules), version, "{name}");
    }
}

#[test]
fn every_library_file_is_still_written_as_it_was_before_format_3() {
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules");
    let mut compared = 0;
    for (name, text) in recorded() {
        // A library file may be retuned or removed after the record was made. Then the
        // record no longer speaks for it, and the test above still pins the writer.
        let Ok(file) = load(&library.join(&name)) else {
            continue;
        };
        let then = parse(&text).unwrap();
        if file != then || bits(&file.rules) != bits(&then.rules) {
            continue;
        }
        assert_eq!(to_toml(&file), text, "{name}");
        compared += 1;
    }
    // On the day of the record all eleven files the library then had are compared; the
    // library may drift from the record later, but not all of it at once without someone
    // looking here. The loop walks the records, not the library, so a file added after the
    // record (`chain.toml`, the first with an `[energy]` table, which the build from before
    // format 3 could not have written) has no record, needs none and is not compared.
    assert!(compared >= 1, "no library file matches its record any more");
}
