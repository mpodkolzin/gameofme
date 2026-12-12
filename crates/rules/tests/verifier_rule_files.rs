//! Verifier's checks on the rule-file loader (milestone 4, second part): hostile files from
//! design section 5, a large random round trip, and files the operating system makes awkward.

use std::path::PathBuf;

use gameofme_rules::{MAX_FILE_BYTES, RuleFile, RuleFileError, load, parse, to_toml};
use gameofme_sim::{Params, RuleSet};

const SAMPLE: &str = include_str!("../../../rules/sample.toml");

fn with(from: &str, to: &str) -> String {
    assert!(SAMPLE.contains(from), "sample does not contain {from:?}");
    SAMPLE.replacen(from, to, 1)
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("verifier_rule_files");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// A small generator of our own, so the test does not lean on the core's.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// ---------------------------------------------------------------------------------------
// Rejected files: every message must carry a line number or a field path.
// ---------------------------------------------------------------------------------------

#[test]
fn hostile_files_are_rejected_with_a_line_or_a_field_path() {
    let row = "[ 0.4,  0.7, -0.5]";
    let cases: Vec<(&str, String, Vec<&str>)> = vec![
        ("only comments", "# a\n# b\n".to_owned(), vec!["format"]),
        (
            "matrix nested three deep",
            with(row, "[[0.4], [0.7], [-0.5]]"),
            vec!["line 13"],
        ),
        (
            "a row holding a table",
            with(row, "{ a = 1 }"),
            vec!["line 13"],
        ),
        ("a row that is a number", with(row, "0.4"), vec!["line 13"]),
        ("1e999", with(row, "[ 1e999,  0.7, -0.5]"), vec!["line 13"]),
        (
            "1_000 as a weight",
            with(row, "[ 1_000,  0.7, -0.5]"),
            vec!["row 0, column 0", "1000.0"],
        ),
        (
            "0x10 as a weight",
            with(row, "[ 0.4,  0x10, -0.5]"),
            vec!["row 0, column 1", "16.0"],
        ),
        (
            "+inf as a weight",
            with(row, "[ 0.4,  0.7, +inf]"),
            vec!["row 0, column 2", "inf"],
        ),
        (
            "-nan as a weight",
            with(row, "[ -nan,  0.7, -0.5]"),
            vec!["row 0, column 0", "NaN"],
        ),
        (
            "+inf as a parameter",
            with("max_speed = 200.0", "max_speed = +inf"),
            vec!["max_speed", "inf"],
        ),
        (
            "-nan as a parameter",
            with("r_peak = 50.0", "r_peak = -nan"),
            vec!["r_peak", "NaN"],
        ),
        (
            "1e300 as a parameter",
            with("friction = 2.0", "friction = 1e300"),
            vec!["friction"],
        ),
        (
            "a name that is a number",
            with("name = \"sample\"", "name = 5"),
            vec!["line 3"],
        ),
        (
            "[params] given twice",
            format!("{SAMPLE}\n[params]\nr_repel = 25.0\n"),
            vec!["line 26"],
        ),
        (
            "[[params]]",
            with("[params]", "[[params]]"),
            vec!["line 18"],
        ),
        (
            "format = 1.0",
            with("format = 1", "format = 1.0"),
            vec!["line 2"],
        ),
        (
            "format = \"1\"",
            with("format = 1", "format = \"1\""),
            vec!["line 2"],
        ),
        (
            "format = -1",
            with("format = 1", "format = -1"),
            vec!["line 2"],
        ),
        (
            "format = 4294967297",
            with("format = 1", "format = 4294967297"),
            vec!["line 2"],
        ),
        (
            "a lone carriage return",
            SAMPLE.replace('\n', "\r"),
            vec!["line 1"],
        ),
        (
            "a NUL in the name",
            with("name = \"sample\"", "name = \"sam\u{0}ple\""),
            vec!["line 3"],
        ),
        (
            "one row of 300 entries",
            format!(
                "format = 1\nname = \"x\"\nmatrix = [[{}]]\n{}",
                vec!["0.0"; 300].join(","),
                &SAMPLE[SAMPLE.find("[params]").unwrap()..]
            ),
            vec!["row 0", "300 entries"],
        ),
    ];
    for (what, text, needles) in cases {
        let error = parse(&text).expect_err(what);
        let message = error.to_string();
        for needle in needles {
            assert!(
                message.contains(needle),
                "{what}: {needle:?} not in {message}"
            );
        }
    }
}

/// 257 rows of 257 entries is rejected by the core's colour limit, naming the count.
#[test]
fn a_square_matrix_of_257_colours_names_the_count_and_the_limit() {
    let line = format!("[{}],\n", vec!["0.5"; 257].join(","));
    let text = format!(
        "format = 1\nname = \"x\"\nmatrix = [\n{}]\n{}",
        line.repeat(257),
        &SAMPLE[SAMPLE.find("[params]").unwrap()..]
    );
    let message = parse(&text).unwrap_err().to_string();
    assert!(message.contains("257"), "{message}");
    assert!(message.contains("256"), "{message}");
}

/// Nesting far beyond any stack: an error with a line, never a stack overflow or a hang.
#[test]
fn deep_nesting_is_an_error_and_not_a_stack_overflow() {
    for depth in [200, 100_000] {
        let tail = &SAMPLE[SAMPLE.find("[params]").unwrap()..];
        let arrays = format!(
            "format = 1\nname = \"x\"\nmatrix = {}{}\n{tail}",
            "[".repeat(depth),
            "]".repeat(depth)
        );
        let unclosed = format!("format = 1\nname = \"x\"\nmatrix = {}\n", "[".repeat(depth));
        let tables = format!(
            "format = 1\nname = \"x\"\nmatrix = {}1{}\n",
            "{a=".repeat(depth),
            "}".repeat(depth)
        );
        let dotted = format!("format = 1\n{} = 1\n", vec!["a"; depth].join("."));
        for text in [arrays, unclosed, tables, dotted] {
            let message = parse(&text).unwrap_err().to_string();
            assert!(message.contains("line "), "depth {depth}: {message}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// Accepted oddities: the value loaded must be exactly the value written.
// ---------------------------------------------------------------------------------------

#[test]
fn a_byte_order_mark_and_windows_line_endings_load_the_same_rules() {
    let plain = parse(SAMPLE).unwrap();
    let bom = parse(&format!("\u{feff}{SAMPLE}")).unwrap();
    assert_eq!(bom, plain);
    let crlf = parse(&SAMPLE.replace('\n', "\r\n")).unwrap();
    assert_eq!(crlf.rules, plain.rules);
    assert_eq!(crlf.name, plain.name);
}

#[test]
fn odd_but_legal_numbers_load_as_the_numbers_they_spell() {
    let file = parse(&with("[ 0.4,  0.7, -0.5]", "[ -0.0,  +1, -1]")).unwrap();
    assert_eq!(file.rules.weight(0, 0).to_bits(), (-0.0_f32).to_bits());
    assert_eq!(file.rules.weight(0, 1), 1.0);
    assert_eq!(file.rules.weight(0, 2), -1.0);

    let file = parse(
        &with("max_speed = 200.0", "max_speed = 1_000")
            .replace("friction = 2.0", "friction = 0x10")
            .replace("force_strength = 100.0", "force_strength = 0o17"),
    )
    .unwrap();
    assert_eq!(file.rules.params().max_speed, 1000.0);
    assert_eq!(file.rules.params().friction, 16.0);
    assert_eq!(file.rules.params().force_strength, 15.0);
}

#[test]
fn params_as_dotted_keys_or_an_inline_table_load_the_same_rules() {
    let plain = parse(SAMPLE).unwrap();
    let head = &SAMPLE[..SAMPLE.find("[params]").unwrap()];
    let dotted = format!(
        "{head}params.r_repel = 25.0\nparams.r_peak = 50.0\nparams.r_attract = 75.0\n\
         params.force_strength = 100.0\nparams.friction = 2.0\nparams.max_speed = 200.0\n"
    );
    assert_eq!(parse(&dotted).unwrap(), plain);
    let inline = format!(
        "params = {{ r_repel = 25.0, r_peak = 50.0, r_attract = 75.0, force_strength = 100.0, \
         friction = 2.0, max_speed = 200.0 }}\n{head}"
    );
    assert_eq!(parse(&inline).unwrap(), plain);
}

/// The matrix is row = subject: a file whose only non-zero entry is in row 2, column 0 gives
/// `weight(2, 0)`, and through the public matrix slice it sits at index 2 * 3 + 0.
#[test]
fn a_single_off_diagonal_entry_lands_at_its_row_major_index() {
    for row in 0..3 {
        for column in 0..3 {
            let mut rows = vec![vec!["0.0"; 3]; 3];
            rows[row][column] = "0.5";
            let matrix: Vec<String> = rows.iter().map(|r| format!("[{}]", r.join(","))).collect();
            let text = format!(
                "format = 1\nname = \"x\"\nmatrix = [{}]\n{}",
                matrix.join(","),
                &SAMPLE[SAMPLE.find("[params]").unwrap()..]
            );
            let file = parse(&text).unwrap();
            for index in 0..9 {
                let expected = if index == row * 3 + column { 0.5 } else { 0.0 };
                assert_eq!(
                    file.rules.matrix()[index],
                    expected,
                    "row {row} column {column}"
                );
            }
            assert_eq!(file.rules.weight(row as u8, column as u8), 0.5);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Round trip over thousands of random valid rule sets.
// ---------------------------------------------------------------------------------------

fn random_weight(rng: &mut Xorshift) -> f32 {
    match rng.below(12) {
        0 => 1.0,
        1 => -1.0,
        2 => 0.0,
        3 => -0.0,
        4 => f32::from_bits(1),
        5 => -f32::MIN_POSITIVE,
        6 => f32::from_bits(0x3f7f_ffff),
        7 => f32::from_bits(0x15ae_43fd),
        _ => loop {
            // Any bit pattern that is a finite value in [-1, 1].
            let value = f32::from_bits(rng.next() as u32);
            if value.abs() <= 1.0 {
                break value;
            }
        },
    }
}

fn random_param(rng: &mut Xorshift) -> f32 {
    match rng.below(8) {
        0 => 0.0,
        1 => f32::MIN_POSITIVE,
        2 => f32::MAX,
        3 => f32::from_bits(0x15ae_43fd),
        _ => loop {
            let value = f32::from_bits(rng.next() as u32 & 0x7fff_ffff);
            if value.is_normal() {
                break value;
            }
        },
    }
}

fn random_text(rng: &mut Xorshift) -> String {
    const PIECES: [&str; 22] = [
        "a",
        "Z",
        " ",
        "\"",
        "\\",
        "\n",
        "\r",
        "\r\n",
        "\t",
        "\u{0}",
        "\u{1b}[31m",
        "\u{7f}",
        "'''",
        "\"\"\"",
        "é",
        "粒子",
        "\u{feff}",
        "\u{2028}",
        "#",
        "=",
        "\u{1f980}",
        "\\n",
    ];
    let mut text = String::new();
    for _ in 0..rng.below(12) {
        text.push_str(PIECES[rng.below(PIECES.len() as u64) as usize]);
    }
    text
}

#[test]
fn thousands_of_random_valid_rule_sets_round_trip_by_bits() {
    let mut rng = Xorshift(0x9e37_79b9_7f4a_7c15);
    let mut checked = 0;
    for round in 0..4000 {
        let colours = match round % 400 {
            0 => 256,
            1 => 1,
            _ => 1 + rng.below(12) as usize,
        };
        let matrix: Vec<f32> = (0..colours * colours)
            .map(|_| random_weight(&mut rng))
            .collect();
        let mut radii = [
            random_param(&mut rng),
            random_param(&mut rng),
            random_param(&mut rng),
        ];
        radii.sort_by(f32::total_cmp);
        let params = Params {
            r_repel: radii[0],
            r_peak: radii[1],
            r_attract: radii[2],
            force_strength: random_param(&mut rng),
            friction: random_param(&mut rng),
            max_speed: random_param(&mut rng),
        };
        let Ok(rules) = RuleSet::new(colours, matrix.clone(), params) else {
            continue;
        };
        let file = RuleFile {
            name: random_text(&mut rng),
            description: random_text(&mut rng),
            rules,
        };
        let text = to_toml(&file);
        let back = parse(&text).unwrap_or_else(|error| panic!("round {round}: {error}\n{text}"));
        assert_eq!(back.name, file.name, "round {round}");
        assert_eq!(back.description, file.description, "round {round}");
        assert_eq!(back.rules.colours(), colours);
        for (index, (a, b)) in back.rules.matrix().iter().zip(&matrix).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "round {round}, weight {index}");
        }
        let (a, b) = (back.rules.params(), &params);
        for (name, x, y) in [
            ("r_repel", a.r_repel, b.r_repel),
            ("r_peak", a.r_peak, b.r_peak),
            ("r_attract", a.r_attract, b.r_attract),
            ("force_strength", a.force_strength, b.force_strength),
            ("friction", a.friction, b.friction),
            ("max_speed", a.max_speed, b.max_speed),
        ] {
            assert_eq!(x.to_bits(), y.to_bits(), "round {round}, {name}");
        }
        // Writing is a fixed point: the text written from the re-read value is the same.
        assert_eq!(to_toml(&back), text, "round {round}");
        checked += 1;
    }
    assert!(checked > 3000, "only {checked} rule sets were valid");
}

// ---------------------------------------------------------------------------------------
// Files the operating system makes awkward.
// ---------------------------------------------------------------------------------------

/// A 100 MB file is refused from its size, without being read. The file is sparse and is
/// removed again.
#[test]
fn a_100_megabyte_file_is_refused_by_size() {
    let path = scratch("huge.toml");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(100 * 1024 * 1024).unwrap();
    drop(file);
    let started = std::time::Instant::now();
    let error = load(&path);
    let elapsed = started.elapsed();
    std::fs::remove_file(&path).unwrap();
    match error {
        Err(RuleFileError::TooLarge { bytes, .. }) => assert_eq!(bytes, 100 * 1024 * 1024),
        other => panic!("expected TooLarge, got {other:?}"),
    }
    assert!(elapsed.as_secs() < 2, "took {elapsed:?}");
}

/// A source that reports a size of zero and never ends: the read itself is capped.
#[cfg(unix)]
#[test]
fn an_endless_source_is_cut_off_at_the_cap() {
    match load(std::path::Path::new("/dev/zero")) {
        Err(RuleFileError::TooLarge { bytes, .. }) => assert_eq!(bytes, MAX_FILE_BYTES + 1),
        other => panic!("expected TooLarge, got {other:?}"),
    }
    let message = load(std::path::Path::new("/dev/null"))
        .unwrap_err()
        .to_string();
    assert!(message.contains("format"), "{message}");
}

#[cfg(unix)]
#[test]
fn a_file_without_read_permission_reports_the_path_and_the_reason() {
    use std::os::unix::fs::PermissionsExt;
    let path = scratch("locked.toml");
    std::fs::write(&path, SAMPLE).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let result = load(&path);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::remove_file(&path).unwrap();
    if result.is_ok() {
        // Running as a user the permission bits do not bind (root): nothing to check.
        return;
    }
    let error = result.unwrap_err();
    assert!(matches!(error, RuleFileError::Io { .. }), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("locked.toml"), "{message}");
    assert!(message.contains("ermission"), "{message}");
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_loop_is_an_error_and_a_link_to_a_file_loads() {
    let looped = scratch("loop.toml");
    let _ = std::fs::remove_file(&looped);
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let result = load(&looped);
    std::fs::remove_file(&looped).unwrap();
    assert!(
        matches!(result, Err(RuleFileError::Io { .. })),
        "{result:?}"
    );

    let target = scratch("target.toml");
    std::fs::write(&target, SAMPLE).unwrap();
    let link = scratch("link.toml");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let result = load(&link);
    std::fs::remove_file(&link).unwrap();
    std::fs::remove_file(&target).unwrap();
    assert_eq!(result.unwrap(), parse(SAMPLE).unwrap());
}
