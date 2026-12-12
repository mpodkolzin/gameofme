//! Verifier's check on the app's command line as a process: every bad invocation must end
//! before a window opens, with exit code 1, one `error:` line on stderr and nothing on
//! stdout. Only failing invocations are run, so no window is ever opened by this test; a
//! child that is still alive after the time limit is killed and reported.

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
fn run_app(args: &[&str]) -> (Option<i32>, String, String) {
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
    let cases: [(&[&str], &[&str]); 12] = [
        (&["--rules"], &["--rules needs a path"]),
        (&["7", "--rules"], &["--rules needs a path"]),
        (&["--rules="], &["--rules needs a path"]),
        (
            &["--rules", &sample, "--rules", &sample],
            &["--rules given more than once"],
        ),
        (&["--help"], &["unknown flag --help"]),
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
