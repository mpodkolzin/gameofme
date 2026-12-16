//! Verifier's check on the app's command line as a process: every bad invocation must end
//! before a window opens, with exit code 1, one `error:` line on stderr and nothing on
//! stdout, and a request for help must end with exit code 0 and the help on stdout. Only
//! invocations that stop before the window are run, so no window is ever opened by this
//! test; a child that is still alive after the time limit is killed and reported.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_gameofme");

fn repo_file(relative: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
        .to_str()
        .unwrap()
        .to_owned()
}

/// Runs the app and returns (exit code, stdout, stderr). Panics if it has not exited within
/// 20 seconds, which would mean it got as far as opening a window.
fn run_app<S: AsRef<OsStr> + std::fmt::Debug>(args: &[S]) -> (Option<i32>, String, String) {
    let mut child = Command::new(BIN)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if started.elapsed() > Duration::from_secs(20) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{args:?}: still running after 20 s; the app did not stop before the window");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn bad_invocations_exit_1_with_one_error_line_before_any_window() {
    let missing = repo_file("rules/nope.toml");
    let bad_weight = repo_file("crates/rules/tests/fixtures/bad_weight.toml");
    let sample = repo_file("rules/sample.toml");
    let directory = repo_file("rules");
    let cases: [(&[&str], &[&str]); 13] = [
        (&["--rules"], &["--rules needs a path"]),
        (&["7", "--rules"], &["--rules needs a path"]),
        (&["--rules="], &["--rules needs a path"]),
        (
            &["--rules", &sample, "--rules", &sample],
            &["--rules given more than once"],
        ),
        (&["--helpx"], &["unknown flag --helpx"]),
        (&["-H"], &["unknown flag -H"]),
        (&["3", "--seed", "4"], &["unknown flag --seed"]),
        (&["--rules", &missing], &["cannot read", "nope.toml"]),
        (&["5", "--rules", &missing], &["cannot read", "nope.toml"]),
        (&[&format!("--rules={missing}"), "5"], &["nope.toml"]),
        (
            &["--rules", &bad_weight],
            &["bad_weight.toml", "row 1, column 2", "1.5"],
        ),
        (&["--rules", &bad_weight, "9"], &["row 1, column 2"]),
        (&["--rules", &directory], &["cannot read"]),
    ];
    for (args, needles) in cases {
        let (code, stdout, stderr) = run_app(args);
        assert_eq!(code, Some(1), "{args:?}: {stderr}");
        assert!(stdout.is_empty(), "{args:?}: {stdout}");
        assert!(stderr.starts_with("error: "), "{args:?}: {stderr}");
        assert_eq!(stderr.matches('\n').count(), 1, "{args:?}: {stderr:?}");
        assert!(stderr.ends_with('\n'), "{args:?}: {stderr:?}");
        for needle in needles {
            assert!(
                stderr.contains(needle),
                "{args:?}: {needle:?} not in {stderr}"
            );
        }
        // Nothing from the engine was logged: the app stopped before building it.
        assert!(!stderr.contains("bevy"), "{args:?}: {stderr}");
    }
}

#[test]
fn help_prints_the_usage_and_the_keys_to_stdout_and_exits_0_before_any_window() {
    let missing = repo_file("rules/nope.toml");
    let cases: [&[&str]; 6] = [
        &["--help"],
        &["-h"],
        &["7", "--help"],
        &["-h", "7"],
        // Help wins over a mistake elsewhere on the line, and nothing is loaded.
        &["--help", "--bogus"],
        &["--rules", &missing, "-h"],
    ];
    let (_, expected, _) = run_app(&["--help"]);
    for args in cases {
        let (code, stdout, stderr) = run_app(args);
        assert_eq!(code, Some(0), "{args:?}: {stderr}");
        assert!(stderr.is_empty(), "{args:?}: {stderr}");
        assert!(
            stdout.starts_with("usage: gameofme [SEED] [--rules PATH]\n"),
            "{args:?}: {stdout}"
        );
        for needle in ["--rules", "--help", "keys:", "restart", "pan", "zoom"] {
            assert!(
                stdout.contains(needle),
                "{args:?}: {needle:?} not in {stdout}"
            );
        }
        assert!(stdout.ends_with('\n'), "{args:?}: {stdout:?}");
        assert_eq!(stdout, expected, "{args:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_non_utf8_argument_exits_1_with_one_error_line_before_any_window() {
    use std::os::unix::ffi::OsStrExt;

    let bad = OsStr::from_bytes(b"a\xffb");
    let cases: [(&[&OsStr], &str); 4] = [
        (&[bad], "argument 1 "),
        (&[OsStr::new("7"), bad], "argument 2 "),
        (&[OsStr::new("--rules"), bad], "argument 2 "),
        // The arguments are read before any of them is understood, so help does not win.
        (&[OsStr::new("--help"), bad], "argument 2 "),
    ];
    for (args, position) in cases {
        let (code, stdout, stderr) = run_app(args);
        assert_eq!(code, Some(1), "{args:?}: {stderr}");
        assert!(stdout.is_empty(), "{args:?}: {stdout}");
        assert!(stderr.starts_with("error: "), "{args:?}: {stderr}");
        assert_eq!(stderr.matches('\n').count(), 1, "{args:?}: {stderr:?}");
        assert!(stderr.ends_with('\n'), "{args:?}: {stderr:?}");
        assert!(stderr.contains(position), "{args:?}: {stderr}");
        assert!(
            stderr.contains("is not valid UTF-8 (usage: gameofme [SEED] [--rules PATH])"),
            "{args:?}: {stderr}"
        );
        assert!(!stderr.contains("bevy"), "{args:?}: {stderr}");
    }
}
