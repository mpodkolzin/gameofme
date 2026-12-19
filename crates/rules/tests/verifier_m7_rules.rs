//! Verifier, milestone 7 task 5 (rule files with conversions), written without the
//! implementer's explanation. Properties over random values, size and time limits, saving.
//!
//! Tests marked `#[ignore = "defect: ..."]` assert the behaviour the documents promise and
//! fail on the code as verified on 2026-12-16; run them with `--ignored`. None is left: the
//! one there was (a save of the full table that `load` refused) was fixed on 2026-12-17 and
//! its test now runs.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use gameofme_rules::{
    MAX_FILE_BYTES, RuleFile, RuleFileError, format_of, load, load_dir, parse, render_numbered,
    save_numbered, to_toml,
};
use gameofme_sim::{Conversion, ConversionSet, Params, Rng, RuleSet};

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "gameofme-verifier-m7-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Bits = (
    usize,
    Vec<u32>,
    [u32; 6],
    Option<(u32, Vec<(usize, usize, usize, u32)>)>,
);

fn bits(rules: &RuleSet) -> Bits {
    let p = rules.params();
    (
        rules.colours(),
        rules.matrix().iter().map(|w| w.to_bits()).collect(),
        [
            p.r_repel,
            p.r_peak,
            p.r_attract,
            p.force_strength,
            p.friction,
            p.max_speed,
        ]
        .map(f32::to_bits),
        rules.conversions().map(|set| {
            (
                set.radius().to_bits(),
                set.rules()
                    .iter()
                    .map(|r| (r.by, r.from, r.to, r.probability.to_bits()))
                    .collect(),
            )
        }),
    )
}

/// A float in `[0, 1]` chosen to be awkward to write and read back.
fn awkward_unit(rng: &mut Rng) -> f32 {
    match rng.next_below(12) {
        0 => 0.0,
        1 => -0.0,
        2 => 1.0,
        3 => f32::from_bits(1),           // the smallest subnormal
        4 => f32::from_bits(0x007f_ffff), // the largest subnormal
        5 => f32::MIN_POSITIVE,
        6 => f32::from_bits(1.0f32.to_bits() - 1), // just below 1
        7 => 0.123_456_79,                         // 9 significant digits to pin
        8 => 0.1 + 0.2,
        9 => f32::from_bits(rng.next_below(0x0080_0000)), // any subnormal
        // Any bit pattern from 0 to 1.0.
        _ => f32::from_bits(rng.next_below(1.0f32.to_bits() + 1)),
    }
}

fn random_rule_set(rng: &mut Rng) -> RuleSet {
    let colours = match rng.next_below(6) {
        0 => 2,
        1 => 256,
        2 => 255,
        _ => 2 + rng.next_below(40) as usize,
    };
    let weight = |rng: &mut Rng| match rng.next_below(8) {
        0 => -0.0,
        1 => f32::from_bits(1),
        2 => -1.0,
        3 => 1.0,
        _ => awkward_unit(rng) * if rng.next_below(2) == 0 { 1.0 } else { -1.0 },
    };
    let matrix: Vec<f32> = (0..colours * colours).map(|_| weight(rng)).collect();
    let r_attract = match rng.next_below(5) {
        0 => 0.0,
        1 => f32::MIN_POSITIVE,
        2 => 3.4e38,
        3 => 75.000_01,
        _ => rng.next_f32() * 300.0,
    };
    let params = Params {
        r_repel: 0.0,
        r_peak: if rng.next_below(2) == 0 {
            0.0
        } else {
            r_attract
        },
        r_attract,
        force_strength: 123.456_79,
        friction: f32::MIN_POSITIVE,
        max_speed: 0.1 + 0.2,
    };
    // A contact radius from 0 to `r_attract`, never subnormal.
    let radius = match rng.next_below(5) {
        0 => 0.0,
        1 => -0.0,
        2 => r_attract,
        3 if r_attract >= f32::MIN_POSITIVE => f32::MIN_POSITIVE,
        _ => {
            let r = r_attract * rng.next_f32();
            if r.is_normal() { r } else { 0.0 }
        }
    };
    // A random subset of the `(by, from)` pairs, in a shuffled order.
    let wanted = match rng.next_below(4) {
        0 => 1,
        1 => colours * colours,
        _ => 1 + rng.next_below(40) as usize,
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut list = Vec::new();
    let mut attempts = 0;
    while list.len() < wanted && attempts < wanted * 3 {
        attempts += 1;
        let (by, from) = if wanted == colours * colours {
            (
                attempts.wrapping_sub(1) / colours % colours,
                (attempts - 1) % colours,
            )
        } else {
            (
                rng.next_below(colours as u32) as usize,
                rng.next_below(colours as u32) as usize,
            )
        };
        if !seen.insert((by, from)) {
            continue;
        }
        let mut to = rng.next_below(colours as u32) as usize;
        if to == from {
            to = (to + 1) % colours;
        }
        list.push(Conversion {
            by,
            from,
            to,
            probability: awkward_unit(rng),
            gain: 0.0,
        });
    }
    // Shuffle: the order is part of the value.
    for i in (1..list.len()).rev() {
        list.swap(i, rng.next_below(i as u32 + 1) as usize);
    }
    RuleSet::new(colours, matrix, params)
        .unwrap()
        .with_conversions(Some(ConversionSet::new(radius, list).unwrap()))
        .unwrap()
}

#[test]
fn parse_of_to_toml_is_bit_identical_and_the_text_is_a_fixed_point_over_random_values() {
    let mut rng = Rng::new(0x7e57_0007);
    let mut most_rules = 0;
    let mut saw_256 = false;
    for round in 0..150 {
        let rules = random_rule_set(&mut rng);
        most_rules = most_rules.max(rules.conversions().unwrap().rules().len());
        saw_256 |= rules.colours() == 256;
        let file = RuleFile {
            name: format!("round-{round}"),
            description: "line one\nline \"two\" \\ # [conversion]\n".to_owned(),
            rules,
        };
        let text = to_toml(&file);
        assert!(
            text.starts_with(
                "# gameofme rule file. Format reference: rules/README.md\nformat = 2\n"
            )
        );
        let back = parse(&text).unwrap_or_else(|error| panic!("round {round}: {error}"));
        assert_eq!(back.name, file.name);
        assert_eq!(back.description, file.description);
        assert_eq!(bits(&back.rules), bits(&file.rules), "round {round}");
        assert_eq!(to_toml(&back), text, "round {round}: not a fixed point");
        assert_eq!(format_of(&back.rules), 2);

        // Dropping the conversions gives a format 1 text whose value is the rest, unchanged.
        let plain = RuleFile {
            rules: file.rules.with_conversions(None).unwrap(),
            ..file.clone()
        };
        let plain_text = to_toml(&plain);
        assert!(plain_text.contains("\nformat = 1\n"));
        assert!(!plain_text.contains("\n[conversion]\n"), "round {round}");
        assert!(
            text.starts_with(&plain_text.replace("format = 1", "format = 2")),
            "round {round}"
        );
        assert_eq!(bits(&parse(&plain_text).unwrap().rules), bits(&plain.rules));
    }
    assert!(saw_256);
    assert_eq!(
        most_rules, 65_536,
        "the full table for 256 colours was among the cases"
    );
}

/// Every `(by, from)` pair of 256 colours: the most rules a rule set can have.
fn full_table(probability: f32) -> RuleSet {
    let list: Vec<Conversion> = (0..256usize)
        .flat_map(|by| (0..256usize).map(move |from| (by, from)))
        .map(|(by, from)| Conversion {
            by,
            from,
            to: (from + 1) % 256,
            probability,
            gain: 0.0,
        })
        .collect();
    RuleSet::new(256, vec![0.5; 256 * 256], Params::default())
        .unwrap()
        .with_conversions(Some(ConversionSet::new(20.0, list).unwrap()))
        .unwrap()
}

#[test]
fn the_full_table_of_256_colours_is_written_and_parsed_in_reasonable_time() {
    let file = RuleFile {
        name: "full".into(),
        description: String::new(),
        rules: full_table(0.5),
    };
    let start = Instant::now();
    let text = to_toml(&file);
    let written = start.elapsed();
    let start = Instant::now();
    let back = parse(&text).unwrap();
    let parsed = start.elapsed();
    println!(
        "full table: {} bytes, written in {written:?}, parsed in {parsed:?}",
        text.len()
    );
    assert_eq!(bits(&back.rules), bits(&file.rules));
    assert!(parsed.as_secs() < 20, "{parsed:?}");
}

/// Was `#[ignore]`d as a defect on 2026-12-16: `save_numbered` wrote the 4,570,775 bytes of
/// this rule set and `load` then refused the file as too large. Since 2026-12-17 the save is
/// refused instead, so nothing is written that cannot be read back, and this test asserts
/// that refusal; a full table that fits is saved and loads.
#[test]
fn what_save_numbered_writes_load_reads_even_for_the_full_table() {
    // 0.123456789 is 9 significant digits; a probability an evolved rule set would have.
    let rules = full_table(0.123_456_79);
    let dir = Scratch::new("full");
    let save_dir = dir.0.join("saves");
    let error = save_numbered(&save_dir, "full", "", &rules).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::FileTooLarge);
    assert_eq!(
        error.to_string(),
        format!(
            "the text written for full-001 is too large: 4570775 bytes; a rule file may be at \
             most {MAX_FILE_BYTES} bytes, so it could not be loaded again and is not saved"
        )
    );
    // Nothing was written, and not even the directory was made.
    assert!(!save_dir.exists());

    // The full table with a short probability fits: it is saved, and what is saved loads.
    let fits = full_table(0.5);
    let path = save_numbered(&save_dir, "full", "", &fits).unwrap();
    let size = fs::metadata(&path).unwrap().len();
    println!("saved {size} bytes; the limit of load is {MAX_FILE_BYTES}");
    assert!(size <= MAX_FILE_BYTES);
    assert_eq!(bits(&load(&path).unwrap().rules), bits(&fits));
}

#[test]
fn the_full_table_size_against_the_load_limit_is_as_recorded() {
    // Pins the sizes behind the test above, so a change is noticed either way: the text
    // `to_toml` writes for each table, and that `render_numbered` gives out only the one
    // `load` would read.
    for (probability, over) in [(0.5, false), (0.123_456_79, true)] {
        let rules = full_table(probability);
        let written = to_toml(&RuleFile {
            name: "full-001".into(),
            description: String::new(),
            rules: rules.clone(),
        });
        println!(
            "p {probability}: {} bytes against {MAX_FILE_BYTES}",
            written.len()
        );
        assert_eq!(
            written.len() as u64 > MAX_FILE_BYTES,
            over,
            "p {probability}: {}",
            written.len()
        );
        match render_numbered("full", 1, "", &rules) {
            Ok((file_name, text)) => {
                assert!(!over, "p {probability}: text over the limit was given out");
                assert_eq!(file_name, "full-001.toml");
                assert_eq!(text, written);
            }
            Err(error) => {
                assert!(over, "p {probability}: {error}");
                assert_eq!(error.kind(), std::io::ErrorKind::FileTooLarge);
                let message = error.to_string();
                assert!(message.contains(&written.len().to_string()), "{message}");
                assert!(message.contains(&MAX_FILE_BYTES.to_string()), "{message}");
            }
        }
    }
}

#[test]
fn a_multi_megabyte_table_is_an_error_or_a_value_and_never_a_hang() {
    let head = "format = 2\nname = \"x\"\nmatrix = [[0.0, 0.1],[0.1, 0.0]]\n[params]\nr_repel = 25.0\nr_peak = 50.0\nr_attract = 75.0\nforce_strength = 100.0\nfriction = 2.0\nmax_speed = 200.0\n[conversion]\nradius = 20.0\nrules = [\n";
    // 300,000 rules with distinct pairs far outside two colours: about 20 MiB.
    let mut text = String::from(head);
    for i in 0..300_000u64 {
        text.push_str(&format!(
            "    {{ by = {}, from = {}, to = 0, probability = 0.25 }},\n",
            i + 2,
            4_000_000_000_000 + i
        ));
    }
    text.push_str("]\n");
    let start = Instant::now();
    let error = parse(&text).unwrap_err().to_string();
    println!(
        "{} bytes of distinct pairs: {:?}: {error}",
        text.len(),
        start.elapsed()
    );
    assert_eq!(
        error,
        "[conversion]: conversion rule 0: by is 2; with 2 colours it must be below 2 (rules and colours count from 0)"
    );
    assert!(start.elapsed().as_secs() < 30);

    // The same rule 300,000 times: the duplicate is rule 1.
    let mut text = String::from(head);
    text.push_str(&"    { by = 0, from = 1, to = 0, probability = 0.25 },\n".repeat(300_000));
    text.push_str("]\n");
    let start = Instant::now();
    let error = parse(&text).unwrap_err().to_string();
    println!(
        "{} bytes of one rule repeated: {:?}: {error}",
        text.len(),
        start.elapsed()
    );
    assert_eq!(
        error,
        "[conversion]: conversion rule 1 has the same by and from as rule 0; a pair may have one rule"
    );

    // A radius written with a million digits, and a rule nested deep.
    let long = format!("{head}]\n").replace(
        "radius = 20.0",
        &format!("radius = 0.{}", "1".repeat(1_000_000)),
    );
    let result = parse(&long);
    println!(
        "a million digits: {:?}",
        result.as_ref().map(|_| "ok").map_err(|e| e
            .to_string()
            .chars()
            .take(120)
            .collect::<String>())
    );
    let deep = format!(
        "{head}    {}0{},\n]\n",
        "{ by = ".repeat(5_000),
        " }".repeat(5_000)
    );
    assert!(matches!(parse(&deep), Err(RuleFileError::Syntax(_))));
}

#[test]
fn a_file_over_the_limit_with_a_conversion_table_is_too_large_and_not_parsed() {
    let dir = Scratch::new("big");
    let path = dir.0.join("big.toml");
    let mut text = String::from(
        "format = 2\nname = \"x\"\nmatrix = [[0.0, 0.1],[0.1, 0.0]]\n[params]\nr_repel = 25.0\nr_peak = 50.0\nr_attract = 75.0\nforce_strength = 100.0\nfriction = 2.0\nmax_speed = 200.0\n[conversion]\nradius = 20.0\nrules = [\n",
    );
    text.push_str(&"    { by = 0, from = 1, to = 0, probability = 0.25 },\n".repeat(100_000));
    text.push_str("]\n");
    fs::write(&path, &text).unwrap();
    assert!(matches!(load(&path), Err(RuleFileError::TooLarge { .. })));
}

#[test]
fn save_then_load_gives_the_value_and_numbering_is_unaffected_by_conversions() {
    let mut rng = Rng::new(99);
    let dir = Scratch::new("save");
    let mut saved = Vec::new();
    for round in 0..12 {
        let mut rules = random_rule_set(&mut rng);
        while rules.conversions().unwrap().rules().len() > 5_000 {
            rules = random_rule_set(&mut rng);
        }
        // Alternate: with conversions, and the same rule set without.
        if round % 2 == 1 {
            rules = rules.with_conversions(None).unwrap();
        }
        let path = save_numbered(&dir.0, "mix", "saved by the verifier", &rules).unwrap();
        assert_eq!(path, dir.0.join(format!("mix-{:03}.toml", round + 1)));
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.name, format!("mix-{:03}", round + 1));
        assert_eq!(loaded.description, "saved by the verifier");
        assert_eq!(bits(&loaded.rules), bits(&rules), "round {round}");
        let text = fs::read_to_string(&path).unwrap();
        let version = if round % 2 == 1 { 1 } else { 2 };
        assert!(text.contains(&format!("\nformat = {version}\n")));
        assert_eq!(text.contains("[conversion]"), version == 2);
        // What was written is exactly what render_numbered gives for that number.
        assert_eq!(
            render_numbered("mix", round + 1, "saved by the verifier", &rules)
                .unwrap()
                .1,
            text
        );
        saved.push((path, text, bits(&rules)));
    }

    // A gap is filled first, and no existing file is touched.
    fs::remove_file(&saved[4].0).unwrap();
    let rules = random_rule_set(&mut Rng::new(5));
    let before: Vec<String> = saved
        .iter()
        .map(|(p, _, _)| fs::read_to_string(p).unwrap_or_default())
        .collect();
    let path = save_numbered(&dir.0, "mix", "", &rules).unwrap();
    assert_eq!(path, saved[4].0);
    let path = save_numbered(&dir.0, "mix", "", &rules).unwrap();
    assert_eq!(path, dir.0.join("mix-013.toml"));
    for (index, (path, text, _)) in saved.iter().enumerate() {
        if index != 4 {
            assert_eq!(
                &fs::read_to_string(path).unwrap(),
                text,
                "{index} was rewritten"
            );
            assert_eq!(&before[index], text);
        }
    }

    // load_dir: both versions, a format 1 file with the table, a format 4 file, in name order.
    fs::write(
        dir.0.join("a-old-with-table.toml"),
        saved[0].1.replace("format = 2", "format = 1"),
    )
    .unwrap();
    fs::write(
        dir.0.join("b-newer.toml"),
        saved[0].1.replace("format = 2", "format = 4"),
    )
    .unwrap();
    let listed = load_dir(&dir.0).unwrap();
    assert_eq!(listed.len(), 15);
    assert_eq!(
        listed[0].1.as_ref().unwrap_err().to_string(),
        "the [conversion] table needs `format = 2`, and this file declares `format = 1`; change the `format` key to 2"
    );
    assert_eq!(
        listed[1].1.as_ref().unwrap_err().to_string(),
        "unsupported format 4: the `format` key must be from 1 to 3, the versions this build reads"
    );
    for (index, (path, result)) in listed[2..14].iter().enumerate() {
        assert_eq!(path, &dir.0.join(format!("mix-{:03}.toml", index + 1)));
        let file = result.as_ref().unwrap();
        if index != 4 {
            assert_eq!(bits(&file.rules), saved[index].2);
            assert_eq!(file.rules.conversions().is_some(), index % 2 == 0);
        }
    }
}

// --- what the README says, checked against the parser ---

fn head2() -> &'static str {
    "format = 2\nname = \"x\"\nmatrix = [[0.0, 0.1, 0.2],[0.1, 0.0, 0.2],[0.1, 0.2, 0.0]]\n[params]\nr_repel = 25.0\nr_peak = 50.0\nr_attract = 75.0\nforce_strength = 100.0\nfriction = 2.0\nmax_speed = 200.0\n"
}

fn message(text: &str) -> String {
    match parse(text) {
        Ok(_) => "loads".to_owned(),
        Err(error) => error.to_string(),
    }
}

#[test]
fn the_check_order_of_the_readme_holds_for_every_adjacent_pair_of_conversion_faults() {
    let conv = |radius: &str, rules: &str| {
        format!(
            "{}[conversion]\nradius = {radius}\nrules = [{rules}]\n",
            head2()
        )
    };
    let good = "{ by = 0, from = 1, to = 0, probability = 0.2 }";
    // 9 before 10: the order of the radii before the contact radius.
    let text = conv("-1.0", "").replace("r_repel = 25.0", "r_repel = 60.0");
    assert!(
        message(&text).starts_with("[params]: radii are out of order"),
        "{}",
        message(&text)
    );
    // 10 before 11.
    assert!(message(&conv("-1.0", "")).starts_with("[conversion]: conversion radius is -1.0;"));
    // 11 before 14 (and 12, 13 cannot apply to an empty list).
    assert!(
        message(&conv("80.0", ""))
            .starts_with("[conversion]: the list of conversion rules is empty")
    );
    // 12 across rules before 13: a later rule's own fault before an earlier rule's colour.
    let m = message(&conv(
        "20.0",
        "{ by = 9, from = 1, to = 0, probability = 0.2 }, { by = 0, from = 2, to = 2, probability = 0.2 }",
    ));
    assert!(
        m.starts_with("[conversion]: conversion rule 1: from and to are the same colour"),
        "{m}"
    );
    // Within 12: from == to, then the probability, then the duplicate.
    let m = message(&conv(
        "20.0",
        &format!("{good}, {{ by = 0, from = 1, to = 1, probability = 7.0 }}"),
    ));
    assert!(m.contains("rule 1: from and to are the same colour"), "{m}");
    let m = message(&conv(
        "20.0",
        &format!("{good}, {{ by = 0, from = 1, to = 2, probability = 7.0 }}"),
    ));
    assert!(m.contains("rule 1: probability is 7.0"), "{m}");
    let m = message(&conv(
        "20.0",
        &format!("{good}, {{ by = 0, from = 1, to = 2, probability = 0.7 }}"),
    ));
    assert!(
        m.contains("rule 1 has the same by and from as rule 0"),
        "{m}"
    );
    // 13: list order, then by, from, to; and before 14.
    let m = message(&conv(
        "80.0",
        &format!("{good}, {{ by = 9, from = 8, to = 7, probability = 0.2 }}"),
    ));
    assert!(m.contains("rule 1: by is 9; with 3 colours"), "{m}");
    let m = message(&conv(
        "80.0",
        "{ by = 0, from = 8, to = 7, probability = 0.2 }",
    ));
    assert!(m.contains("rule 0: from is 8"), "{m}");
    let m = message(&conv(
        "80.0",
        "{ by = 0, from = 1, to = 7, probability = 0.2 }",
    ));
    assert!(m.contains("rule 0: to is 7"), "{m}");
    // 14 alone.
    assert_eq!(
        message(&conv("80.0", good)),
        "[conversion]: conversion radius is 80.0; it must be at most r_attract, which is 75.0"
    );
    // 4 before 7: a wrong type inside the table before a bad weight.
    let m = message(&conv("\"x\"", good).replace("[0.0, 0.1, 0.2]", "[5.0, 0.1, 0.2]"));
    assert!(m.starts_with("TOML parse error at line 12"), "{m}");
    // 2 before 3 before 4.
    let m = message(&conv("\"x\"", good).replace("format = 2", "format = 0"));
    assert!(m.starts_with("unsupported format 0"), "{m}");
    let m = message(&format!(
        "frictoin = 1\n{}",
        conv("\"x\"", good).replace("format = 2", "format = 1")
    ));
    assert!(
        m.starts_with("the [conversion] table needs `format = 2`"),
        "{m}"
    );
}

#[test]
fn spellings_the_readme_does_not_mention_that_load() {
    // The README's type for `rules` is "array of inline tables" and it says a file "may end
    // with" the table. TOML has other spellings of the same value; all of them load. Recorded,
    // not judged: the README is silent on them.
    let rule = "by = 0\nfrom = 1\nto = 0\nprobability = 0.2\n";
    let array_of_tables = format!(
        "{}[conversion]\nradius = 20.0\n[[conversion.rules]]\n{rule}",
        head2()
    );
    let inline = format!(
        "{}[conversion]\nradius = 20.0\nrules = [ {{ by = 0, from = 1, to = 0, probability = 0.2 }} ]\n",
        head2()
    );
    let a = parse(&array_of_tables).unwrap();
    let b = parse(&inline).unwrap();
    assert_eq!(bits(&a.rules), bits(&b.rules));
    // Written back, both are the one layout.
    assert_eq!(to_toml(&a), to_toml(&b));
    // Before `[params]`.
    let early = inline.replace("[params]", "[conversion]\nradius = 20.0\nrules = [ { by = 0, from = 1, to = 0, probability = 0.2 } ]\n[params]");
    let early = early.rsplit_once("[conversion]").unwrap().0.to_owned();
    assert_eq!(bits(&parse(&early).unwrap().rules), bits(&b.rules));
    // Hexadecimal colours.
    let hex = inline.replace("by = 0, from = 1", "by = 0x0, from = 0b1");
    assert_eq!(bits(&parse(&hex).unwrap().rules), bits(&b.rules));
}

#[test]
fn negative_zero_is_accepted_where_the_readme_says_not_negative() {
    // README: the radius is "finite, not negative, not subnormal" and the probability "must
    // be in [0, 1]". `-0.0` passes both and is kept as written. Recorded as observed.
    let text = format!(
        "{}[conversion]\nradius = -0.0\nrules = [ {{ by = 0, from = 1, to = 0, probability = -0.0 }} ]\n",
        head2()
    );
    let file = parse(&text).unwrap();
    let set = file.rules.conversions().unwrap();
    assert_eq!(set.radius().to_bits(), (-0.0f32).to_bits());
    assert_eq!(set.rules()[0].probability.to_bits(), (-0.0f32).to_bits());
    let written = to_toml(&file);
    assert!(written.contains("radius = -0.0\n"));
    assert!(written.contains("probability = -0.0 }"));
    assert_eq!(bits(&parse(&written).unwrap().rules), bits(&file.rules));
}

#[test]
fn every_rejection_of_a_conversion_names_a_place() {
    // Either a TOML error with a line, or a message starting with the table's name.
    let conv = |body: &str| format!("{}[conversion]\n{body}", head2());
    let rule = |r: &str| conv(&format!("radius = 20.0\nrules = [ {r} ]\n"));
    let cases = [
        conv(""),
        conv("radius = 20.0\n"),
        conv("rules = []\n"),
        conv("radius = \"x\"\nrules = []\n"),
        conv("radius = nan\nrules = []\n"),
        conv("radius = inf\nrules = []\n"),
        conv("radius = 1e-40\nrules = []\n"),
        conv("radius = 20.0\nrules = []\n"),
        conv("radius = 20.0\nrules = 5\n"),
        conv("radius = 20.0\nrules = []\nextra = 1\n"),
        conv("radius = 20.0\nradius = 20.0\nrules = []\n"),
        format!(
            "{}[conversion]\nradius = 1.0\n",
            conv("radius = 20.0\nrules = []\n")
        ),
        format!("{}[[conversion]]\nradius = 1.0\n", head2()),
        rule("[0, 1, 0, 0.2]"),
        rule("{}"),
        rule("{ by = 0, from = 1, to = 0 }"),
        rule("{ by = -1, from = 1, to = 0, probability = 0.2 }"),
        rule("{ by = 1.0, from = 1, to = 0, probability = 0.2 }"),
        rule("{ by = 18446744073709551616, from = 1, to = 0, probability = 0.2 }"),
        rule("{ by = 99999999999999999999999999999999, from = 1, to = 0, probability = 0.2 }"),
        rule("{ by = 18446744073709551615, from = 1, to = 0, probability = 0.2 }"),
        rule("{ by = 3, from = 1, to = 0, probability = 0.2 }"),
        rule("{ by = 0, from = 1, to = 1, probability = 0.2 }"),
        rule("{ by = 0, from = 1, to = 0, probability = nan }"),
        rule("{ by = 0, from = 1, to = 0, probability = inf }"),
        rule("{ by = 0, from = 1, to = 0, probability = 1.5 }"),
        rule("{ by = 0, from = 1, to = 0, probability = \"1\" }"),
        rule("{ by = 0, from = 1, to = 0, probability = 0.2, x = 1 }"),
        rule("{ by = 0, by = 0, from = 1, to = 0, probability = 0.2 }"),
        rule(
            "{ by = 0, from = 1, to = 0, probability = 0.2 }, { by = 0, from = 1, to = 2, probability = 0.2 }",
        ),
    ];
    for text in cases {
        let message = message(&text);
        let placed = message.starts_with("[conversion]: conversion r")
            || message.starts_with("[conversion]: the list of conversion rules is empty")
            || (message.starts_with("TOML parse error at line ") && message.lines().count() >= 4);
        assert!(placed, "{message}\n--- for ---\n{text}");
        println!("{}", message.replace('\n', " | "));
    }
}
