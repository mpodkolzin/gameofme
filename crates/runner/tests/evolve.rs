//! The `gameofme-evolve` program as a process: exit codes, and what goes to stdout and stderr.
//! What the commands do is unit tested in `evolution::cli` and `evolution::store`.

use std::path::PathBuf;
use std::process::{Command, Output};

use gameofme_runner::evolution::archive::{Length, Protocol, Strategy};
use gameofme_runner::evolution::store::{Manifest, Store};
use serde_json::Value;

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn evolve(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_gameofme-evolve"))
        .args(args)
        .output()
        .expect("the program starts")
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("the output is UTF-8")
}

#[test]
fn a_small_run_is_resumed_and_shown_by_the_program_and_not_started_again() {
    let temp =
        TempDir(std::env::temp_dir().join(format!("gameofme-evolve-{}", std::process::id())));
    let dir = temp.0.join("run");
    // No flag gives a protocol other than the search's, so the library starts the run.
    let length = Length {
        steps: 20,
        burn_in: 0,
    };
    let protocol = Protocol {
        world: (620.0, 348.0),
        particles: 150,
        standard: length,
        late: length,
        seeds: vec![1],
    };
    let manifest = Manifest::new(5, Strategy::Random, 3, protocol).unwrap();
    Store::create(&dir, manifest).unwrap();
    let dir = dir.to_str().unwrap();

    // Stopped by the clock after one generation, which has a code of its own.
    let stopped = evolve(&["resume", dir, "--generations=2", "--max-hours=1e-9"]);
    let progress = text(&stopped.stderr);
    assert_eq!(stopped.status.code(), Some(3), "{progress}");
    assert_eq!(text(&stopped.stdout), "");
    assert!(progress.contains("stopped by --max-hours"), "{progress}");

    let resumed = evolve(&["resume", dir, "--generations", "2"]);
    let progress = text(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{progress}");
    assert_eq!(text(&resumed.stdout), "");
    assert!(progress.contains("\ngeneration 2 of 2: "), "{progress}");

    let shown = evolve(&["show", dir]);
    assert_eq!(shown.status.code(), Some(0));
    assert_eq!(text(&shown.stderr), "");
    let document: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(document["generations"], 2);

    // Tiny, as the run is: at most a few simulations on the confirmation seeds.
    let confirmed = evolve(&["confirm", dir]);
    let progress = text(&confirmed.stderr);
    assert_eq!(confirmed.status.code(), Some(0), "{progress}");
    assert_eq!(text(&confirmed.stdout), "");
    let id = document["run_id"].as_str().unwrap();
    assert!(progress.contains(&format!("the id of this run is {id}\n")));
    assert!(temp.0.join("run/confirm.json").exists());

    let compared = evolve(&["compare", dir, dir]);
    assert_eq!(compared.status.code(), Some(1));
    assert!(text(&compared.stderr).contains("the same run"));

    let again = evolve(&[
        "start",
        dir,
        "--seed=1",
        "--generations=1",
        "--population=1",
    ]);
    assert_eq!(again.status.code(), Some(1));
    assert_eq!(text(&again.stdout), "");
    let message = text(&again.stderr);
    assert!(
        message.starts_with("error: ") && message.contains("already exists"),
        "{message}"
    );
}

#[test]
fn an_external_run_takes_a_step_from_a_directory_of_files() {
    let name = format!("gameofme-evolve-step-{}", std::process::id());
    let temp = TempDir(std::env::temp_dir().join(name));
    let length = Length {
        steps: 20,
        burn_in: 0,
    };
    let protocol = Protocol {
        world: (620.0, 348.0),
        particles: 150,
        standard: length,
        late: length,
        seeds: vec![1],
    };
    let manifest = Manifest::new(5, Strategy::External, 2, protocol).unwrap();
    let run = temp.0.join("run");
    Store::create(&run, manifest).unwrap();
    let proposals = temp.0.join("proposals");
    std::fs::create_dir(&proposals).unwrap();
    std::fs::write(proposals.join("a.toml"), "format = 1").unwrap();
    let (dir, from) = (run.to_str().unwrap(), proposals.to_str().unwrap());
    let step = ["step", dir, "--proposals", from];

    let early = evolve(&step);
    assert_eq!(early.status.code(), Some(1));
    assert!(text(&early.stderr).contains("no generation 1 yet"));
    let first = evolve(&["resume", dir, "--generations=1"]);
    assert_eq!(first.status.code(), Some(0));
    let made = evolve(&step);
    let progress = text(&made.stderr);
    assert_eq!(made.status.code(), Some(0), "{progress}");
    assert_eq!(text(&made.stdout), "");
    assert!(progress.contains("8 generations are left"), "{progress}");

    let shown = evolve(&["show", dir]);
    let document: Value = serde_json::from_slice(&shown.stdout).unwrap();
    assert_eq!(document["generations"], 2);
    assert_eq!(document["last_generation"]["unusable"], 2);
}

#[test]
fn a_bad_command_line_exits_with_2_and_help_with_0() {
    let bad = evolve(&["resume"]);
    assert_eq!(bad.status.code(), Some(2));
    assert_eq!(
        text(&bad.stderr),
        "error: resume needs the directory of the run\n"
    );
    let help = evolve(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(text(&help.stdout).starts_with("gameofme-evolve start DIR"));
}
