//! Tests of the app with a rule set that adapts (milestone 8, design section 7): the panel's
//! block, and what a nudge, `N`, a library switch, `R`, `Shift+R` and a save do to the
//! controller.

use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use gameofme_sim::{Adaptation, AdaptationStatus, Params, RuleSet, Simulation};

use crate::controls::{Controls, ControlsPlugin, LibraryEntry};
use crate::host::{HostRes, MemoryHost};
use crate::panel::{PanelPlugin, PanelRoot, panel_model};
use crate::simulation::{SimConfig, SimPlugin, SimState, build_simulation_with_rules};

const SEED: u64 = 7;
const EVERY: u32 = 5;

/// Dense enough that some particles, and not all, are in clusters.
fn dense() -> SimConfig {
    SimConfig {
        world_width: 400.0,
        world_height: 225.0,
        particles: 100,
        ..SimConfig::default()
    }
}

/// Three colours, each drawn to the next. No weight is near an end, so a small bias moves
/// every one of them.
fn plain() -> RuleSet {
    RuleSet::new(
        3,
        vec![0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4],
        Params::default(),
    )
    .unwrap()
}

fn hold() -> Adaptation {
    Adaptation {
        low: 0.4,
        high: 0.6,
        every: EVERY,
        integral_gain: 0.06,
        proportional_gain: 0.1,
        bias_limit: 2.0,
    }
}

fn adapting(adaptation: Adaptation) -> RuleSet {
    plain().with_adaptation(Some(adaptation)).unwrap()
}

/// What a [`MemoryHost`] was asked to save: file names and texts.
type Saves = Arc<Mutex<Vec<(String, String)>>>;

/// The running app, without a window, and the saves its host receives. The library has the
/// entry `plain`, without an adaptation, and `other`, with a band of its own.
fn headless(rules: RuleSet) -> (App, Saves) {
    let host = MemoryHost::default();
    let saves = host.saves.clone();
    let entry = |name: &str, rules| LibraryEntry {
        name: name.to_owned(),
        rules,
    };
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(TimeUpdateStrategy::FixedTimesteps(1))
        .insert_resource(HostRes(Box::new(host)))
        .add_plugins((
            SimPlugin {
                config: dense(),
                seed: SEED,
                rules: Some(rules),
            },
            ControlsPlugin {
                seed: SEED,
                named: Some("start".to_owned()),
                library: vec![entry("plain", plain()), entry("other", other())],
                status: "library: test".to_owned(),
                warnings: Vec::new(),
            },
            PanelPlugin,
        ));
    // The first update has no elapsed time and takes no step.
    app.update();
    assert_eq!(state(&app).sim.step_count(), 0);
    (app, saves)
}

fn other() -> RuleSet {
    adapting(Adaptation {
        low: 0.1,
        high: 0.2,
        ..hold()
    })
}

fn state(app: &App) -> &SimState {
    app.world().resource::<SimState>()
}

fn status(app: &App) -> AdaptationStatus {
    state(app).sim.adaptation().expect("the rules adapt")
}

/// Runs `steps` frames of one step each.
fn run(app: &mut App, steps: u32) {
    let before = state(app).sim.step_count();
    for _ in 0..steps {
        app.update();
    }
    assert_eq!(state(app).sim.step_count(), before + u64::from(steps));
}

/// Runs to step 63, between two readings, and asserts that the controller is acting.
fn run_until_biased(app: &mut App) -> AdaptationStatus {
    run(app, 63);
    let status = status(app);
    assert!(status.reading.is_some());
    assert_ne!(status.bias, 0.0, "the test shows nothing without a bias");
    let sim = &state(app).sim;
    assert_ne!(sim.matrix_in_force(), sim.rules().matrix());
    status
}

/// Presses the keys for one frame. The frame's step comes before the keys are handled.
fn tap(app: &mut App, pressed: &[KeyCode]) {
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    for &key in pressed {
        keys.press(key);
    }
    app.update();
    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
    for &key in pressed {
        keys.release(key);
    }
    keys.clear();
}

/// The panel's text as the model gives it.
fn model_text(state: &SimState, controls: &Controls) -> String {
    let model = panel_model(state, controls);
    model.spans.iter().map(|span| span.text.as_str()).collect()
}

fn text_now(app: &App) -> String {
    model_text(state(app), app.world().resource::<Controls>())
}

/// The panel's span entities, in order.
fn span_entities(app: &mut App) -> Vec<Entity> {
    let world = app.world_mut();
    let children = world
        .query_filtered::<&Children, With<PanelRoot>>()
        .single(world)
        .unwrap();
    children.iter().collect()
}

/// The panel's text as the entities show it.
fn drawn_text(app: &mut App) -> String {
    let entities = span_entities(app);
    entities
        .iter()
        .map(|entity| app.world().get::<TextSpan>(*entity).unwrap().0.clone())
        .collect()
}

/// The lines of the adaptation block, empty when there is none.
fn block(text: &str) -> Vec<&str> {
    text.lines()
        .skip_while(|line| !line.starts_with("adaptation"))
        .take(2)
        .collect()
}

/// A state outside the app, after `steps` steps, and its controls.
fn stepped(rules: RuleSet, steps: u32) -> (SimState, Controls) {
    let mut sim = build_simulation_with_rules(&dense(), SEED, &rules).unwrap();
    for _ in 0..steps {
        sim.step();
    }
    let state = SimState {
        sim,
        seed: SEED,
        config: dense(),
        rules: Some(rules),
        paused: false,
        generation: 0,
    };
    let controls = Controls::new(
        SEED,
        Some("start".to_owned()),
        Vec::new(),
        "library: test".to_owned(),
    );
    (state, controls)
}

fn text_after(rules: RuleSet, steps: u32) -> (String, SimState) {
    let (state, controls) = stepped(rules, steps);
    (model_text(&state, &controls), state)
}

// --- the block ---

#[test]
fn the_model_before_the_first_reading_is_this_exact_text() {
    let expected = "\
rules: start     seed 7
        0      1      2
 0   +0.40  +0.70  -0.50
 1   -0.50  +0.40  +0.70
 2   +0.70  -0.50  +0.40
selected: force on colour 0 from colour 0 = 0.4
   r_repel          25
   r_peak           50
   r_attract        75
   force_strength   100
   friction         2
   max_speed        200
adaptation  clustered 0.4 to 0.6
   no reading yet   bias +0.00
library: test
arrows move | Tab matrix/params | -/= change (Shift fine) | N random | [ ] library
S save | Space pause | . step | R next seed | Shift+R same seed | F view | H hide";
    let (text, _) = text_after(adapting(hold()), EVERY - 1);
    assert_eq!(text, expected);
}

#[test]
fn the_block_is_all_an_adaptation_adds_and_the_matrix_shown_is_the_authored_one() {
    let (with, state) = text_after(adapting(hold()), 60);
    let (without, _) = text_after(plain(), 60);
    assert!(!without.contains("adaptation"));
    assert!(!without.contains("bias"));

    let status = state.sim.adaptation().unwrap();
    assert!(status.bias.abs() >= 0.01, "{status:?}");
    let reading = status.reading.unwrap();
    let expected = format!(
        "adaptation  clustered 0.4 to 0.6\n   now {reading:.2}   bias {:+.2}\n",
        status.bias
    );
    assert!(with.contains(&expected), "{with}");
    // The matrix lines are among those that are equal, though the weights in force differ.
    assert_ne!(state.sim.matrix_in_force(), plain().matrix());
    assert_eq!(with.replace(&expected, ""), without);
}

#[test]
fn a_bias_at_its_limit_is_marked_at_both_ends() {
    // Bands on either side of every reading here, and a gain that takes the bias to its
    // limit at once. By step 60 the reading is above 0.
    for (low, high, bias) in [(0.99, 1.0, "+0.05"), (0.0, 0.001, "-0.05")] {
        let rules = adapting(Adaptation {
            low,
            high,
            proportional_gain: 100.0,
            bias_limit: 0.05,
            ..hold()
        });
        let (text, state) = text_after(rules, 60);
        let reading = state.sim.adaptation().unwrap().reading.unwrap();
        assert_eq!(
            block(&text),
            [
                format!("adaptation  clustered {low} to {high}"),
                format!("   now {reading:.2}   bias {bias}  at limit"),
            ]
        );
    }
}

#[test]
fn a_controller_that_only_measures_is_not_marked_at_its_limit() {
    // At this limit a reading above the band makes the core's bias -0.0, shown without sign.
    for (low, high, negative) in [(0.99, 1.0, false), (0.0, 0.001, true)] {
        let rules = adapting(Adaptation {
            low,
            high,
            bias_limit: 0.0,
            ..hold()
        });
        let (text, _) = text_after(rules.clone(), 0);
        assert_eq!(block(&text)[1], "   no reading yet   bias +0.00");
        let (text, state) = text_after(rules, 60);
        let status = state.sim.adaptation().unwrap();
        assert_eq!(status.bias.is_sign_negative(), negative);
        let reading = status.reading.unwrap();
        assert_eq!(block(&text)[1], format!("   now {reading:.2}   bias +0.00"));
    }
}

// --- the refresh ---

#[test]
fn the_panel_is_rebuilt_when_the_live_line_changes_and_not_in_between() {
    let (mut app, _) = headless(adapting(hold()));
    let mut entities = span_entities(&mut app);
    let mut text = drawn_text(&mut app);
    let mut rebuilds = 0;
    for _ in 0..100 {
        run(&mut app, 1);
        let now = drawn_text(&mut app);
        assert_eq!(now, text_now(&app), "the screen lags the model");
        let step = state(&app).sim.step_count();
        let new_entities = span_entities(&mut app);
        assert_eq!(new_entities != entities, now != text, "step {step}");
        if now != text {
            assert!(step.is_multiple_of(u64::from(EVERY)), "step {step}");
            assert_ne!(block(&now)[1], block(&text)[1]);
            rebuilds += 1;
        }
        entities = new_entities;
        text = now;
    }
    // At most one per reading, and more than the first.
    assert!((2..=20).contains(&rebuilds), "{rebuilds}");
}

// --- the keys ---

#[test]
fn a_nudge_keeps_the_adaptation_and_the_bias() {
    let (mut app, _) = headless(adapting(hold()));
    let before = run_until_biased(&mut app);

    tap(&mut app, &[KeyCode::Equal]);
    let sim = &state(&app).sim;
    assert_eq!(sim.step_count(), 64);
    assert_eq!(sim.adaptation(), Some(before));
    assert_eq!(sim.rules().adaptation(), Some(&hold()));
    // The edit is of the authored weight, 0.4, and the bias is on top of it.
    let mut matrix = plain().matrix().to_vec();
    matrix[0] = 0.5;
    assert_eq!(sim.rules().matrix(), matrix);
    assert_eq!(state(&app).rules.as_ref(), Some(sim.rules()));
    let in_force = sim.rules().adapted(before.bias).unwrap();
    assert_eq!(sim.matrix_in_force(), in_force.matrix());
    assert!(text_now(&app).contains("\n 0   +0.50  +0.70  -0.50\n"));
}

#[test]
fn n_keeps_the_adaptation_and_starts_the_controller_again() {
    let (mut app, _) = headless(adapting(hold()));
    run_until_biased(&mut app);

    tap(&mut app, &[KeyCode::KeyN]);
    let sim = &state(&app).sim;
    assert_eq!(sim.step_count(), 0);
    assert_ne!(sim.rules().matrix(), plain().matrix());
    assert_eq!(sim.rules().adaptation(), Some(&hold()));
    assert_eq!(sim.matrix_in_force(), sim.rules().matrix());
    assert_eq!(block(&text_now(&app))[1], "   no reading yet   bias +0.00");
    // It is a working controller, not only a table.
    run(&mut app, EVERY);
    assert!(status(&app).reading.is_some());
}

#[test]
fn a_library_switch_brings_the_adaptation_of_the_entry_or_none() {
    let (mut app, _) = headless(adapting(hold()));
    run_until_biased(&mut app);

    tap(&mut app, &[KeyCode::BracketRight]);
    let sim = &state(&app).sim;
    assert_eq!(sim.rules(), &plain());
    assert_eq!(sim.adaptation(), None);
    assert_eq!(sim.matrix_in_force(), plain().matrix());
    assert!(block(&text_now(&app)).is_empty());
    assert!(block(&drawn_text(&mut app)).is_empty());

    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(state(&app).sim.rules(), &other());
    assert_eq!(
        block(&drawn_text(&mut app)),
        [
            "adaptation  clustered 0.1 to 0.2",
            "   no reading yet   bias +0.00"
        ]
    );
}

/// Asserts that the app is at the start of the run of `rules` at `seed`, then that it stays
/// step for step with that run, bias included.
fn assert_replays(app: &mut App, rules: &RuleSet, seed: u64) {
    assert_eq!(state(app).seed, seed);
    let mut fresh: Simulation = build_simulation_with_rules(&dense(), seed, rules).unwrap();
    assert_eq!(
        status(app),
        AdaptationStatus {
            reading: None,
            bias: 0.0
        }
    );
    for step in 0..=60 {
        if step > 0 {
            run(app, 1);
            fresh.step();
        }
        let sim = &state(app).sim;
        assert_eq!(sim.step_count(), step);
        assert_eq!(sim.particles(), fresh.particles(), "step {step}");
        assert_eq!(sim.adaptation(), fresh.adaptation(), "step {step}");
        assert_eq!(sim.matrix_in_force(), fresh.matrix_in_force());
    }
    assert_ne!(status(app).bias, 0.0);
}

#[test]
fn shift_r_replays_the_run_with_its_bias_and_r_runs_the_next_seed() {
    let rules = adapting(hold());
    let (mut app, _) = headless(rules.clone());
    run(&mut app, 60);
    let first = (state(&app).sim.particles().clone(), status(&app));
    assert_ne!(first.1.bias, 0.0);

    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
    assert_replays(&mut app, &rules, SEED);
    assert_eq!(state(&app).sim.particles(), &first.0);
    assert_eq!(status(&app), first.1);

    tap(&mut app, &[KeyCode::KeyR]);
    assert_eq!(state(&app).sim.rules(), &rules);
    assert_replays(&mut app, &rules, SEED + 1);
    assert_ne!(state(&app).sim.particles(), &first.0);
}

#[test]
fn a_save_holds_the_authored_weights_and_the_adaptation() {
    let rules = adapting(hold());
    let (mut app, saves) = headless(rules.clone());
    run_until_biased(&mut app);

    tap(&mut app, &[KeyCode::KeyS]);
    // Again after an edit, which must not carry the bias into the authored weights.
    tap(&mut app, &[KeyCode::Equal]);
    tap(&mut app, &[KeyCode::KeyS]);
    assert_ne!(status(&app).bias, 0.0);

    let saves = saves.lock().unwrap();
    assert_eq!(saves.len(), 2);
    for (_, text) in saves.iter() {
        assert!(text.contains("\n[adaptation]\n"), "{text}");
    }
    let saved = |index: usize| gameofme_rules::parse(&saves[index].1).unwrap().rules;
    assert_eq!(saved(0), rules);
    let mut matrix = plain().matrix().to_vec();
    matrix[0] = 0.5;
    assert_eq!(saved(1), rules.with_matrix(matrix).unwrap());
    assert_ne!(saved(1).matrix(), state(&app).sim.matrix_in_force());
}
