//! VERIFIER TESTS for milestone 7, stage 2 (design 07, section 12.6): the app with a rule
//! set that has energy rules and gains, driven headlessly through the keys with a
//! `MemoryHost`. Added by the verifier; nothing here is production code.

use gameofme_sim::EnergySet;

use super::*;

/// The design's example (section 12.4) with a larger probability and smaller starting
/// energies, so that a short dense run converts and starves many times.
fn chain() -> RuleSet {
    let table = EnergySet::new(vec![0.5, 0.0, 0.75], vec![1.0, 0.0, 1.0], vec![2, 1, 1]).unwrap();
    let eat = Conversion {
        by: 0,
        from: 1,
        to: 0,
        probability: 0.05,
        gain: 0.25,
    };
    three(Params::default())
        .with_energy(Some(table))
        .unwrap()
        .with_conversions(Some(ConversionSet::new(30.0, vec![eat]).unwrap()))
        .unwrap()
}

/// A second entry with energy: awkward values, a `-0.0` gain, energy on four colours.
fn awkward() -> RuleSet {
    let table = EnergySet::new(
        vec![0.1, 1e-30, 3.4028235e38, -0.0],
        vec![0.123_456_79, 0.0, 1e30, 2.0],
        vec![3, 1, 0, 3],
    )
    .unwrap();
    let list = vec![
        Conversion {
            by: 0,
            from: 1,
            to: 2,
            probability: 0.3,
            gain: -0.0,
        },
        Conversion {
            by: 2,
            from: 3,
            to: 0,
            probability: 1.0,
            gain: f32::MAX,
        },
    ];
    RuleSet::random(4, Params::default(), &mut Rng::new(44))
        .unwrap()
        .with_energy(Some(table))
        .unwrap()
        .with_conversions(Some(ConversionSet::new(25.0, list).unwrap()))
        .unwrap()
}

fn energy_library() -> Vec<LibraryEntry> {
    vec![
        entry("plain", three(Params::default())),
        entry("chain", chain()),
        entry("cycle", cycle()),
        entry("awkward", awkward()),
    ]
}

/// The parts of a rule set that no key may change, as bits.
fn fixed_parts(rules: &RuleSet) -> (Vec<u32>, Vec<usize>) {
    let mut floats = Vec::new();
    let mut ints = Vec::new();
    if let Some(set) = rules.conversions() {
        floats.push(set.radius().to_bits());
        for r in set.rules() {
            floats.extend([r.probability.to_bits(), r.gain.to_bits()]);
            ints.extend([r.by, r.from, r.to]);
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

fn energy_bits(sim: &Simulation) -> Vec<u32> {
    sim.particles()
        .energy()
        .iter()
        .map(|e| e.to_bits())
        .collect()
}

/// Everything a replay must reproduce.
fn full(sim: &Simulation) -> (Vec<u8>, Vec<u32>, u64, u64) {
    (
        sim.particles().colours().to_vec(),
        energy_bits(sim),
        sim.converted(),
        sim.starved(),
    )
}

fn chain_app(host: MemoryHost) -> App {
    headless(
        dense(),
        Box::new(host),
        Some((chain(), "chain".into())),
        energy_library(),
    )
}

/// Presses a key that the unsaved-edits guard may stop, and presses it again if it did.
fn tap_through_guard(app: &mut App, keys: &[KeyCode]) {
    tap(app, keys);
    if controls(app).status == UNSAVED_STATUS {
        tap(app, keys);
    }
}

/// A run with energy in the app is the core stepped directly, energies and counters
/// included; a weight nudge and a parameter nudge mid-run keep every particle's energy (the
/// twin gets the same rules through `set_rules`), and the run goes on as the twin does.
#[test]
fn nudges_mid_run_keep_the_particle_energies() {
    let rules = chain();
    let config = dense();
    let mut app = chain_app(MemoryHost::default());
    let mut twin = from_seed(&config, &rules, SEED);
    let same = |app: &App, twin: &Simulation, context: &str| {
        let sim = &state(app).sim;
        assert_eq!(sim.step_count(), twin.step_count(), "{context}");
        assert_eq!(sim.particles(), twin.particles(), "{context}");
        assert_eq!(energy_bits(sim), energy_bits(twin), "{context}");
        assert_eq!(full(sim), full(twin), "{context}");
        assert_eq!(sim.rules(), twin.rules(), "{context}");
    };
    same(&app, &twin, "spawn");
    assert_eq!(state(&app).sim.particles().energy().len(), config.particles);
    for _ in 0..80 {
        app.update();
        twin.step();
        same(&app, &twin, "running");
    }
    assert!(twin.starved() > 0 && twin.converted() > 0, "too quiet");

    // A weight nudge: the frame steps with the old rules, then the rules change.
    tap(&mut app, &[KeyCode::Equal]);
    twin.step();
    let before = energy_bits(&twin);
    let nudged = nudge(
        &rules,
        Target::Weight {
            subject: 0,
            other: 0,
        },
        Direction::Up,
        Step::Coarse,
    )
    .unwrap();
    assert_eq!(fixed_parts(&nudged), fixed_parts(&rules));
    twin.set_rules(nudged.clone()).unwrap();
    assert_eq!(energy_bits(&twin), before, "set_rules kept the energies");
    same(&app, &twin, "after the weight nudge");
    assert_ne!(state(&app).sim.rules(), &rules, "the nudge did nothing");
    for _ in 0..40 {
        app.update();
        twin.step();
        same(&app, &twin, "after the weight nudge");
    }

    // A parameter nudge (friction, fine).
    tap(&mut app, &[KeyCode::Tab]);
    twin.step();
    for _ in 0..4 {
        tap(&mut app, &[KeyCode::ArrowDown]);
        twin.step();
    }
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Equal]);
    twin.step();
    let rules_now = state(&app).sim.rules().clone();
    assert_ne!(rules_now.params(), nudged.params(), "no parameter moved");
    assert_eq!(fixed_parts(&rules_now), fixed_parts(&rules));
    twin.set_rules(rules_now).unwrap();
    same(&app, &twin, "after the parameter nudge");
    for _ in 0..60 {
        app.update();
        twin.step();
        same(&app, &twin, "after the parameter nudge");
    }
    assert_eq!(state(&app).generation, 0, "a nudge rebuilt the simulation");
}

/// `Shift+R` replays a run with energy exactly (colours, energy bits and both counters at
/// every step), `R` does not, and the replayed run's counts are the ones the runner reports
/// for the same rule set, seed and shape.
#[test]
fn shift_r_replays_a_run_with_energy_and_matches_the_runner() {
    let rules = chain();
    let config = dense();
    let mut app = chain_app(MemoryHost::default());
    let steps = 200usize;
    let run = |app: &mut App| {
        let mut history = vec![full(&state(app).sim)];
        for _ in 0..steps {
            app.update();
            history.push(full(&state(app).sim));
        }
        history
    };
    let first = run(&mut app);
    let (_, _, converted, starved) = first[steps].clone();
    assert!(converted > 50 && starved > 50, "{converted} {starved}");

    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
    assert_eq!(state(&app).sim.step_count(), 0);
    assert_eq!(
        (state(&app).sim.converted(), state(&app).sim.starved()),
        (0, 0)
    );
    assert_eq!(run(&mut app), first, "Shift+R replays");

    // The runner on the same rule set, seed and shape.
    let settings = gameofme_runner::RunSettings {
        world: (config.world_width, config.world_height),
        particles: config.particles,
        steps: steps as u64,
        burn_in: 0,
        seeds: vec![SEED],
        population_every: Some(10),
        ..gameofme_runner::RunSettings::defaults_for(&rules)
    };
    let report = gameofme_runner::run(&rules, &settings).unwrap();
    let population = report.runs[0].population.as_ref().unwrap();
    for (record, counts) in (0..=steps).step_by(10).zip(0..) {
        let colours = &first[record].0;
        for (colour, series) in population.counts.iter().enumerate().take(3) {
            let in_app = colours.iter().filter(|c| **c as usize == colour).count() as u32;
            assert_eq!(series[counts], in_app, "colour {colour} at step {record}");
        }
    }
    let energy = population
        .energy
        .as_ref()
        .expect("the runner reports energy");
    assert_eq!((energy.converted, energy.starved), (converted, starved));

    tap(&mut app, &[KeyCode::KeyR]);
    assert_eq!(state(&app).seed, SEED + 1);
    assert_ne!(run(&mut app), first, "R gave the same run");
}

/// `N`, a library switch there and back, and a save keep the energy table and the gains bit
/// for bit; `N` and a switch start again from spawn energy; a switch to an entry without
/// energy empties the energies.
#[test]
fn n_switches_and_saves_keep_the_energy_table_and_the_gains() {
    let config = dense();
    let host = MemoryHost::default();
    let saves = host.saves.clone();
    let mut app = chain_app(host);
    let saved = || saves.lock().unwrap().clone();
    let original = fixed_parts(&chain());
    for _ in 0..50 {
        app.update();
    }

    // S, unedited: format 3, parses back to the rule set in force.
    tap(&mut app, &[KeyCode::KeyS]);
    let (name, text) = saved().last().cloned().expect("nothing was saved");
    println!("{name}:\n{text}");
    assert!(text.contains("format = 3"), "{text}");
    assert!(
        text.contains("[energy]") && text.contains("gain = 0.25"),
        "{text}"
    );
    let back = gameofme_rules::parse(&text).unwrap();
    assert_eq!(&back.rules, state(&app).sim.rules());
    assert_eq!(fixed_parts(&back.rules), original);

    // A nudge, then N (pressed again past the unsaved-edits guard).
    tap(&mut app, &[KeyCode::Minus]);
    tap_through_guard(&mut app, &[KeyCode::KeyN]);
    let after_n = state(&app).sim.rules().clone();
    assert_ne!(after_n, chain(), "N changed nothing");
    assert_eq!(fixed_parts(&after_n), original, "N changed a fixed part");
    assert_eq!(state(&app).sim.step_count(), 0);
    let spawn = from_seed(&config, &after_n, state(&app).seed);
    assert_eq!(
        state(&app).sim.particles(),
        spawn.particles(),
        "N: spawn energy"
    );
    assert_eq!(energy_bits(&state(&app).sim), energy_bits(&spawn));

    // S after N: the description says what was kept, and the file is format 3.
    tap(&mut app, &[KeyCode::KeyS]);
    let (_, text) = saved().last().cloned().unwrap();
    assert!(text.contains("format = 3"), "{text}");
    let back = gameofme_rules::parse(&text).unwrap();
    println!("after N: {}", back.description);
    assert!(
        back.description.contains("conversions") && back.description.contains("energy"),
        "{}",
        back.description
    );
    assert_eq!(fixed_parts(&back.rules), original);
    assert_eq!(&back.rules, state(&app).sim.rules());

    // Round the library: each entry arrives with exactly its own fixed parts, at step 0,
    // with spawn energy or none.
    let entries = energy_library();
    let mut seen = Vec::new();
    for _ in 0..2 * entries.len() {
        for _ in 0..7 {
            app.update();
        }
        tap_through_guard(&mut app, &[KeyCode::BracketRight]);
        let Origin::Named { name } = controls(&app).origin.clone() else {
            panic!("a switch left a random origin");
        };
        let entry = entries.iter().find(|e| e.name == name).unwrap();
        let sim = &state(&app).sim;
        assert_eq!(sim.rules(), &entry.rules, "{name}");
        assert_eq!(
            fixed_parts(sim.rules()),
            fixed_parts(&entry.rules),
            "{name}"
        );
        assert_eq!(sim.step_count(), 0, "{name}");
        let spawn = from_seed(&config, &entry.rules, state(&app).seed);
        assert_eq!(sim.particles(), spawn.particles(), "{name}");
        assert_eq!(energy_bits(sim), energy_bits(&spawn), "{name}");
        assert_eq!(
            sim.particles().energy().is_empty(),
            entry.rules.energy().is_none(),
            "{name}"
        );
        // A save of each entry parses back equal, in the lowest format that holds it.
        tap(&mut app, &[KeyCode::KeyS]);
        let (_, text) = saved().last().cloned().unwrap();
        let back = gameofme_rules::parse(&text).unwrap();
        assert_eq!(&back.rules, &entry.rules, "{name}");
        assert_eq!(
            fixed_parts(&back.rules),
            fixed_parts(&entry.rules),
            "{name}"
        );
        let format = match (entry.rules.energy(), entry.rules.conversions()) {
            (Some(_), _) => 3,
            (None, Some(_)) => 2,
            (None, None) => 1,
        };
        assert!(
            text.contains(&format!("format = {format}")),
            "{name}: {text}"
        );
        assert_eq!(text.contains("gain"), format == 3, "{name}: {text}");
        seen.push(name);
    }
    for entry in &entries {
        assert!(seen.contains(&entry.name), "{} never reached", entry.name);
    }
}

/// Long random key sequences on a library with and without energy: the fixed parts of the
/// rule set in force are always those of the entry (or start-up rule set) it came from, the
/// energy array is full under energy rules and empty without, every energy is finite, and
/// nothing panics.
#[test]
fn random_key_sequences_never_change_the_energy_table_or_the_gains() {
    let keys: [&[KeyCode]; 16] = [
        &[KeyCode::Equal],
        &[KeyCode::Minus],
        &[KeyCode::ShiftLeft, KeyCode::Equal],
        &[KeyCode::ShiftLeft, KeyCode::Minus],
        &[KeyCode::ArrowDown],
        &[KeyCode::ArrowRight],
        &[KeyCode::ArrowUp],
        &[KeyCode::Tab],
        &[KeyCode::KeyN],
        &[KeyCode::BracketRight],
        &[KeyCode::BracketLeft],
        &[KeyCode::KeyS],
        &[KeyCode::Space],
        &[KeyCode::Period],
        &[KeyCode::KeyR],
        &[KeyCode::ShiftLeft, KeyCode::KeyR],
    ];
    let entries = energy_library();
    let host = MemoryHost::default();
    let saves = host.saves.clone();
    let mut app = chain_app(host);
    let mut rng = Rng::new(0xA99);
    let mut expected = fixed_parts(&chain());
    let (mut with_energy, mut without) = (0, 0);
    for press in 0..2500 {
        let key = keys[rng.next_below(keys.len() as u32) as usize];
        let origin_before = controls(&app).origin.clone();
        tap(&mut app, key);
        let origin = controls(&app).origin.clone();
        if origin != origin_before
            && let Origin::Named { name } = &origin
        {
            let entry = entries.iter().find(|e| &e.name == name).unwrap();
            expected = fixed_parts(&entry.rules);
        }
        let sim = &state(&app).sim;
        assert_eq!(
            fixed_parts(sim.rules()),
            expected,
            "press {press}: {key:?} from {origin_before:?} to {origin:?}"
        );
        let energy = sim.particles().energy();
        if sim.rules().energy().is_some() {
            with_energy += 1;
            assert_eq!(energy.len(), sim.particles().len(), "press {press}");
            assert!(energy.iter().all(|e| e.is_finite() && *e >= 0.0));
        } else {
            without += 1;
            assert!(energy.is_empty(), "press {press}");
            assert_eq!(sim.starved(), 0, "press {press}");
        }
    }
    assert!(
        with_energy > 300 && without > 300,
        "{with_energy} {without}"
    );
    // Every save made on the way parses, and one with energy is format 3.
    let saved = saves.lock().unwrap().clone();
    assert!(saved.len() > 20, "{}", saved.len());
    for (name, text) in &saved {
        let back = gameofme_rules::parse(text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            text.contains("format = 3"),
            back.rules.energy().is_some(),
            "{name}"
        );
    }
}

/// The panel with energy: the block of section 12.6, and the same text before and after
/// steps (it shows rules, not live energy). Awkward values are printed for the record.
#[test]
fn the_panel_shows_the_energy_block_and_does_not_change_while_stepping() {
    let mut app = chain_app(MemoryHost::default());
    let text = text_of(&model(&app));
    let lines: Vec<&str> = text.lines().collect();
    let at = lines
        .iter()
        .position(|l| *l == "energy")
        .expect("no energy line");
    assert_eq!(lines[at - 1], "   0 + 1 -> 0   p 0.05  gain 0.25", "{text}");
    assert_eq!(lines[at + 1], "   0  start 0.5  drain 1  -> 2", "{text}");
    assert_eq!(lines[at + 2], "   2  start 0.75  drain 1  -> 1", "{text}");
    assert_eq!(lines[at + 3], "library: test", "{text}");
    for _ in 0..60 {
        app.update();
    }
    assert_eq!(text_of(&model(&app)), text);
    assert_eq!(drawn_text(&mut app), text);

    let mut app = headless(
        dense(),
        Box::new(MemoryHost::default()),
        Some((awkward(), "awkward".into())),
        Vec::new(),
    );
    app.update();
    let text = text_of(&model(&app));
    println!("{text}");
    let longest = text.lines().map(str::len).max().unwrap();
    println!("longest line: {longest} characters");

    // Without energy: no energy line and no gain anywhere.
    let app = headless(
        dense(),
        Box::new(MemoryHost::default()),
        Some((cycle(), "cycle".into())),
        Vec::new(),
    );
    let text = text_of(&model(&app));
    assert!(!text.contains("energy") && !text.contains("gain"), "{text}");
}
