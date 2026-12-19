//! VERIFIER TESTS for milestone 7, task 8: the real `rules/cycle.toml` in the app, through
//! the native host on the real library directory, and the three small fixes (the description
//! of a save after `N`, the status line at the conversion radius, the save size limit as the
//! app reports it). Added by the verifier; nothing here is production code.
//!
//! Saves go under `target/verifier-m7/cycle-*/saved/`, never into `saved-rules/`.

use super::*;

fn repo_rules() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules")
}

/// The app on the real library, with saves in a scratch directory. No `--rules`.
fn real_app(tag: &str, seed: &str) -> (App, PathBuf) {
    let save_dir = scratch(tag).join("saved");
    let host = NativeWith {
        args: vec![seed.into()],
        native: NativeHost {
            library_dir: repo_rules(),
            save_dir: save_dir.clone(),
        },
    };
    let Launch::Run(setup) = setup_from_args(&host).unwrap() else {
        panic!("a run was asked for");
    };
    assert_eq!(setup.status, "library: 11 entries", "{:?}", setup.warnings);
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    add_game_headless(&mut app, *setup, Box::new(host));
    app.update();
    (app, save_dir)
}

/// Presses `]` until the origin is the named entry (at most once round the library).
fn switch_to(app: &mut App, name: &str) {
    for _ in 0..12 {
        if controls(app).origin
            == (Origin::Named {
                name: name.to_owned(),
            })
        {
            return;
        }
        tap(app, &[KeyCode::BracketRight]);
        if controls(app).status == UNSAVED_STATUS {
            tap(app, &[KeyCode::BracketRight]);
        }
    }
    panic!("no library entry named {name}: {:?}", controls(app).origin);
}

fn the_cycle_file() -> gameofme_rules::RuleFile {
    gameofme_rules::load(&repo_rules().join("cycle.toml")).unwrap()
}

#[test]
fn s_on_the_unmodified_cycle_entry_writes_a_file_that_loads_back_equal() {
    let (mut app, save_dir) = real_app("cycle-save", "1");
    switch_to(&mut app, "cycle");
    let cycle = the_cycle_file();
    assert_eq!(state(&app).sim.rules(), &cycle.rules);
    assert_eq!(state(&app).sim.step_count(), 0);

    tap(&mut app, &[KeyCode::KeyS]);
    let path = save_dir.join("cycle-001.toml");
    assert!(
        controls(&app).status.starts_with("saved "),
        "{}",
        controls(&app).status
    );
    let saved = gameofme_rules::load(&path).unwrap();
    assert_eq!(saved.name, "cycle-001");
    assert_eq!(saved.rules, cycle.rules);
    // `]` without `N`: a named origin, so nothing about kept conversions.
    assert_eq!(
        saved.description,
        "Saved from the gameofme app. Started from cycle. App seed 1."
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("\nformat = 2\n") && text.contains("\n[conversion]\n"),
        "{text}"
    );
    println!("saved: {}", path.display());
    // The file is left in place for the runner (the verifier's report compares the two).
}

#[test]
fn the_description_after_n_says_the_conversions_were_kept_only_when_there_are_any() {
    let (mut app, save_dir) = real_app("cycle-n", "5");
    let cycle = the_cycle_file();

    // `]` to cycle, nudge, save: named, edited.
    switch_to(&mut app, "cycle");
    tap(&mut app, &[KeyCode::Equal]);
    tap(&mut app, &[KeyCode::KeyS]);
    let edited = gameofme_rules::load(&save_dir.join("cycle-001.toml")).unwrap();
    assert_eq!(
        edited.description,
        "Saved from the gameofme app. Started from cycle, then edited by hand. App seed 5."
    );
    assert_eq!(edited.rules.conversions(), cycle.rules.conversions());

    // `N` on the converting entry: random weights, conversions kept, and the file says so.
    tap(&mut app, &[KeyCode::KeyN]);
    let Origin::Random { rule_seed } = controls(&app).origin.clone() else {
        panic!("N gives a random origin: {:?}", controls(&app).origin);
    };
    assert_eq!(
        state(&app).sim.rules().conversions(),
        cycle.rules.conversions()
    );
    assert_ne!(state(&app).sim.rules().matrix(), cycle.rules.matrix());
    tap(&mut app, &[KeyCode::KeyS]);
    let name = format!("random-{rule_seed}-001");
    let random = gameofme_rules::load(&save_dir.join(format!("{name}.toml"))).unwrap();
    assert_eq!(
        random.description,
        format!(
            "Saved from the gameofme app. Started from random weights (rule seed {rule_seed}) \
             with the conversions of the rule set before them. App seed 5."
        )
    );
    assert_eq!(random.rules.conversions(), cycle.rules.conversions());

    // `N` again: still converting, still said.
    tap(&mut app, &[KeyCode::KeyN]);
    tap(&mut app, &[KeyCode::KeyS]);
    let Origin::Random { rule_seed: second } = controls(&app).origin.clone() else {
        panic!();
    };
    assert_ne!(second, rule_seed);
    let again = gameofme_rules::load(&save_dir.join(format!("random-{second}-001.toml"))).unwrap();
    assert!(
        again
            .description
            .contains("with the conversions of the rule set before them"),
        "{}",
        again.description
    );

    // A static entry, then `N`: no conversions, and the description is the old one.
    switch_to(&mut app, "frost");
    assert!(state(&app).sim.rules().conversions().is_none());
    tap(&mut app, &[KeyCode::KeyN]);
    let Origin::Random { rule_seed: third } = controls(&app).origin.clone() else {
        panic!();
    };
    assert!(state(&app).sim.rules().conversions().is_none());
    tap(&mut app, &[KeyCode::KeyS]);
    let plain = std::fs::read_dir(&save_dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&format!("random-{third}-"))
        })
        .max()
        .unwrap();
    let plain = gameofme_rules::load(&plain).unwrap();
    assert!(plain.rules.conversions().is_none());
    assert_eq!(
        plain.description,
        format!(
            "Saved from the gameofme app. Started from random weights (rule seed {third}). \
             App seed 5."
        )
    );
}

#[test]
fn the_status_names_the_conversion_radius_on_the_real_cycle_and_nothing_on_a_static_entry() {
    let (mut app, _) = real_app("cycle-status", "1");
    switch_to(&mut app, "cycle");
    // Radius 60, r_peak 50, r_attract 75: 70, 65, 60, then held.
    let values = press_down(&mut app, &[KeyCode::Minus], 3);
    assert_eq!(values, [70.0, 65.0, 60.0]);
    assert_eq!(controls(&app).status, "r_attract = 60.0");
    for keys in [
        &[KeyCode::Minus][..],
        &[KeyCode::ShiftLeft, KeyCode::Minus][..],
    ] {
        tap(&mut app, keys);
        assert_eq!(
            controls(&app).status,
            "r_attract stays at 60.0 (the conversion radius)"
        );
        assert_eq!(state(&app).sim.rules().params().r_attract, 60.0);
    }
    // The upper limit of the same rule set: no reason.
    for _ in 0..60 {
        tap(&mut app, &[KeyCode::Equal]);
    }
    assert_eq!(controls(&app).status, "r_attract stays at 300.0");

    // r_peak raised to the radius: now r_peak is what holds r_attract, and no reason is given.
    let (mut app, _) = real_app("cycle-status-2", "1");
    switch_to(&mut app, "cycle");
    press_down(&mut app, &[KeyCode::Minus], 3);
    tap(&mut app, &[KeyCode::ArrowUp]);
    assert_eq!(controls(&app).cursor, Target::Param(ParamField::RPeak));
    tap(&mut app, &[KeyCode::Equal]);
    tap(&mut app, &[KeyCode::Equal]);
    assert_eq!(state(&app).sim.rules().params().r_peak, 60.0);
    tap(&mut app, &[KeyCode::Equal]);
    assert_eq!(controls(&app).status, "r_peak stays at 60.0");
    tap(&mut app, &[KeyCode::ArrowDown]);
    tap(&mut app, &[KeyCode::Minus]);
    println!("r_peak = radius = r_attract: {}", controls(&app).status);
    assert_eq!(controls(&app).status, "r_attract stays at 60.0");

    // A static entry: the status is what it was before conversions existed.
    let (mut app, _) = real_app("cycle-status-3", "1");
    switch_to(&mut app, "frost");
    let frost = state(&app).sim.rules().clone();
    assert!(frost.conversions().is_none());
    let r_peak = frost.params().r_peak;
    for _ in 0..80 {
        press_down(&mut app, &[KeyCode::Minus], 1);
    }
    assert_eq!(state(&app).sim.rules().params().r_attract, r_peak);
    assert_eq!(
        controls(&app).status,
        format!("r_attract stays at {r_peak:?}")
    );
}
