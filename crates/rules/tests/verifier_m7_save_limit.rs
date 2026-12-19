//! VERIFIER TESTS for milestone 7, task 8: `render_numbered` and `save_numbered` refuse text
//! larger than the load limit. Added by the verifier; the boundary is found by padding the
//! description, so the text is exactly `MAX_FILE_BYTES` and then one byte more.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use gameofme_rules::{MAX_FILE_BYTES, load, render_numbered, save_numbered};
use gameofme_sim::{Conversion, ConversionSet, Params, RuleSet};

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("verifier-m7-save-limit-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn small_rules() -> RuleSet {
    let rule = |by, from| Conversion {
        by,
        from,
        to: by,
        probability: 0.02,
        gain: 0.0,
    };
    RuleSet::new(
        3,
        vec![-0.3, 0.6, -0.3, -0.3, -0.3, 0.6, 0.6, -0.3, -0.3],
        Params::default(),
    )
    .unwrap()
    .with_conversions(Some(
        ConversionSet::new(60.0, vec![rule(0, 1), rule(1, 2), rule(2, 0)]).unwrap(),
    ))
    .unwrap()
}

/// A description of plain letters that makes the rendered text exactly `bytes` long.
fn description_for(bytes: u64, rules: &RuleSet) -> String {
    let (_, empty) = render_numbered("pad", 1, "x", rules).unwrap();
    let padding = bytes as usize - empty.len();
    "x".repeat(1 + padding)
}

#[test]
fn text_of_exactly_the_limit_is_saved_and_loads_and_one_byte_more_is_refused_with_nothing_written()
{
    let rules = small_rules();

    // Exactly the limit: rendered, saved, and `load` reads it back.
    let at_limit = description_for(MAX_FILE_BYTES, &rules);
    let (name, text) = render_numbered("pad", 1, &at_limit, &rules).unwrap();
    assert_eq!(name, "pad-001.toml");
    assert_eq!(text.len() as u64, MAX_FILE_BYTES);
    let dir = scratch("at");
    let path = save_numbered(&dir, "pad", &at_limit, &rules).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_FILE_BYTES);
    let back = load(&path).expect("a file of exactly the limit loads");
    assert_eq!(back.rules, rules);
    assert_eq!(back.description, at_limit);
    let _ = std::fs::remove_dir_all(&dir);

    // One byte more: refused by both, with both sizes in the message, and nothing is made,
    // not even the directory.
    let over = description_for(MAX_FILE_BYTES + 1, &rules);
    let error = render_numbered("pad", 1, &over, &rules).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FileTooLarge);
    let message = error.to_string();
    println!("render_numbered: {message}");
    assert!(message.contains("pad-001"), "{message}");
    assert!(
        message.contains(&(MAX_FILE_BYTES + 1).to_string()),
        "{message}"
    );
    assert!(message.contains(&MAX_FILE_BYTES.to_string()), "{message}");

    let dir = scratch("over");
    let error = save_numbered(&dir, "pad", &over, &rules).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FileTooLarge);
    println!("save_numbered: {error}");
    assert!(
        !dir.exists(),
        "the directory was created for a refused save"
    );

    // In a directory that exists and already holds pad-001: still nothing new.
    std::fs::create_dir_all(&dir).unwrap();
    let first = save_numbered(&dir, "pad", "small", &rules).unwrap();
    let before = std::fs::read(&first).unwrap();
    let error = save_numbered(&dir, "pad", &over, &rules).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FileTooLarge);
    assert!(error.to_string().contains("pad-002"), "{error}");
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, ["pad-001.toml"]);
    assert_eq!(std::fs::read(&first).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the limit is measured in: bytes of UTF-8, not characters. A description of two-byte
/// characters that is under the limit in characters and over it in bytes is refused.
#[test]
fn the_limit_counts_bytes_not_characters() {
    let rules = small_rules();
    let description = "é".repeat((MAX_FILE_BYTES / 2 + 10) as usize);
    assert!((description.chars().count() as u64) < MAX_FILE_BYTES);
    let error = render_numbered("pad", 1, &description, &rules).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FileTooLarge, "{error}");
}
