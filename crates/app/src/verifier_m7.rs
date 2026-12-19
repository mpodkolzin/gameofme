//! VERIFIER TESTS for milestone 7, task 6 (the app with conversions). Added by the verifier,
//! not by the implementer; nothing here is production code. The module lives inside the
//! crate because the app is a binary and its items are private to it.
//!
//! Files these tests create go under `target/verifier-m7/`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use gameofme_sim::{
    Conversion, ConversionSet, Params, Rng, RuleSet, Simulation, World as SimWorld,
};

use crate::controls::{Controls, ControlsPlugin, LibraryEntry, Origin, UNSAVED_STATUS};
use crate::edit::{Direction, ParamField, Step, Target, nudge};
use crate::host::{Host, HostRes, LibraryFile, MemoryHost, NativeHost};
use crate::panel::{PanelModel, PanelPlugin, PanelRoot, SpanStyle, panel_model};
use crate::simulation::{SimConfig, SimPlugin, SimState};
use crate::{Launch, add_game, setup_from_args};

const SEED: u64 = 7;

fn scratch(tag: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/verifier-m7")
        .join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Dense, so particles touch from the first steps.
fn dense() -> SimConfig {
    SimConfig {
        world_width: 400.0,
        world_height: 225.0,
        particles: 200,
        ..SimConfig::default()
    }
}

fn rule(by: usize, from: usize, to: usize, probability: f32) -> Conversion {
    Conversion {
        by,
        from,
        to,
        probability,
        gain: 0.0,
    }
}

fn three(params: Params) -> RuleSet {
    RuleSet::new(
        3,
        vec![0.3, 0.6, -0.4, -0.4, 0.3, 0.6, 0.6, -0.4, 0.3],
        params,
    )
    .unwrap()
}

fn cycle_with(params: Params, radius: f32, probability: f32) -> RuleSet {
    let set = ConversionSet::new(
        radius,
        vec![
            rule(0, 1, 0, probability),
            rule(1, 2, 1, probability),
            rule(2, 0, 2, probability),
        ],
    )
    .unwrap();
    three(params).with_conversions(Some(set)).unwrap()
}

fn cycle() -> RuleSet {
    cycle_with(Params::default(), 20.0, 0.5)
}

/// Four colours and `count` rules, each with its own pair and its own probability.
fn many(count: usize) -> RuleSet {
    let list: Vec<Conversion> = (0..4)
        .flat_map(|by| (0..4).map(move |from| (by, from)))
        .take(count)
        .enumerate()
        .map(|(index, (by, from))| rule(by, from, (from + 1) % 4, (index + 1) as f32 / 16.0))
        .collect();
    assert_eq!(list.len(), count);
    RuleSet::random(4, Params::default(), &mut Rng::new(4))
        .unwrap()
        .with_conversions(Some(ConversionSet::new(12.5, list).unwrap()))
        .unwrap()
}

/// 256 colours with eight rules that name the highest colours.
fn wide() -> RuleSet {
    let list = (0..8).map(|i| rule(255 - i, 248 + i, 247, 0.25)).collect();
    RuleSet::random(256, Params::default(), &mut Rng::new(256))
        .unwrap()
        .with_conversions(Some(ConversionSet::new(30.0, list).unwrap()))
        .unwrap()
}

fn entry(name: &str, rules: RuleSet) -> LibraryEntry {
    LibraryEntry {
        name: name.to_owned(),
        rules,
    }
}

fn library() -> Vec<LibraryEntry> {
    vec![
        entry("plain", three(Params::default())),
        entry("cycle", cycle()),
        entry("many", many(9)),
        entry(
            "six",
            RuleSet::random(6, Params::default(), &mut Rng::new(6)).unwrap(),
        ),
        entry("wide", wide()),
        entry(
            "tight",
            cycle_with(
                Params {
                    r_peak: 50.0,
                    r_attract: 52.0,
                    ..Params::default()
                },
                52.0,
                1.0,
            ),
        ),
    ]
}

fn headless(
    config: SimConfig,
    host: Box<dyn Host>,
    rules: Option<(RuleSet, String)>,
    library: Vec<LibraryEntry>,
) -> App {
    let mut app = App::new();
    let (rules, named) = rules.unzip();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(TimeUpdateStrategy::FixedTimesteps(1))
        .insert_resource(HostRes(host))
        .add_plugins((
            SimPlugin {
                config,
                seed: SEED,
                rules,
            },
            ControlsPlugin {
                seed: SEED,
                named,
                library,
                status: "library: test".to_owned(),
                warnings: Vec::new(),
            },
            PanelPlugin,
        ));
    // The first update has no elapsed time and takes no step.
    app.update();
    assert_eq!(app.world().resource::<SimState>().sim.step_count(), 0);
    app
}

/// Presses the keys for one frame. With `FixedTimesteps(1)` the frame also takes one step
/// unless the simulation is paused.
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

fn state(app: &App) -> &SimState {
    app.world().resource::<SimState>()
}

fn controls(app: &App) -> &Controls {
    app.world().resource::<Controls>()
}

fn text_of(model: &PanelModel) -> String {
    model.spans.iter().map(|span| span.text.as_str()).collect()
}

fn model(app: &App) -> PanelModel {
    panel_model(state(app), controls(app))
}

fn drawn_text(app: &mut App) -> String {
    let world = app.world_mut();
    let root = world
        .query_filtered::<Entity, With<PanelRoot>>()
        .single(world)
        .unwrap();
    let children: Vec<Entity> = world
        .get::<Children>(root)
        .map(|children| children.iter().collect())
        .unwrap_or_default();
    children
        .iter()
        .map(|entity| world.get::<TextSpan>(*entity).unwrap().0.clone())
        .collect()
}

fn from_seed(config: &SimConfig, rules: &RuleSet, seed: u64) -> Simulation {
    Simulation::from_seed(
        SimWorld::new(config.world_width, config.world_height).unwrap(),
        rules.clone(),
        config.particles,
        (1.0 / config.steps_per_second) as f32,
        seed,
    )
    .unwrap()
}

fn colours(app: &App) -> Vec<u8> {
    state(app).sim.particles().colours().to_vec()
}

/// The conversion block of a panel text: from the `conversion` line to the line before the
/// status line.
fn block(text: &str) -> Vec<String> {
    text.lines()
        .skip_while(|line| !line.starts_with("conversion"))
        .take_while(|line| line.starts_with("conversion") || line.starts_with("   "))
        .map(str::to_owned)
        .collect()
}

// ---------------------------------------------------------------------------------------
// every key, in long random sequences
// ---------------------------------------------------------------------------------------

#[test]
fn random_key_sequences_never_change_the_conversions_except_by_a_library_switch() {
    const KEYS: [&[KeyCode]; 22] = [
        &[KeyCode::Equal],
        &[KeyCode::Minus],
        &[KeyCode::ShiftLeft, KeyCode::Equal],
        &[KeyCode::ShiftLeft, KeyCode::Minus],
        &[KeyCode::Minus],
        &[KeyCode::Minus],
        &[KeyCode::ArrowDown],
        &[KeyCode::ArrowUp],
        &[KeyCode::ArrowLeft],
        &[KeyCode::ArrowRight],
        &[KeyCode::Tab],
        &[KeyCode::KeyN],
        &[KeyCode::KeyN],
        &[KeyCode::BracketRight],
        &[KeyCode::BracketRight],
        &[KeyCode::BracketLeft],
        &[KeyCode::KeyS],
        &[KeyCode::KeyR],
        &[KeyCode::ShiftRight, KeyCode::KeyR],
        &[KeyCode::Space],
        &[KeyCode::Period],
        &[KeyCode::KeyH],
    ];
    for (start, sequence_seed) in [
        (None, 1u64),
        (Some((cycle(), "cycle".to_owned())), 2),
        (Some((many(9), "many".to_owned())), 3),
    ] {
        let host = MemoryHost::default();
        let library = library();
        let mut app = headless(
            dense(),
            Box::new(host.clone()),
            start.clone(),
            library.clone(),
        );
        let launched = start
            .as_ref()
            .and_then(|(rules, _)| rules.conversions().cloned());
        let mut rng = Rng::new(sequence_seed);
        let mut saves_seen = 0;
        let mut switches = 0;
        let mut with_conversions = 0;
        let mut colour_changes = 0;
        let mut before = colours(&app);
        for frame in 0..1_500 {
            let keys = KEYS[rng.next_below(KEYS.len() as u32) as usize];
            let index_before = controls(&app).library_index;
            let generation = state(&app).generation;
            tap(&mut app, keys);
            let context = format!("start {sequence_seed}, frame {frame}, keys {keys:?}");
            let state = state(&app);
            let controls = controls(&app);
            let rules = state.sim.rules();

            // The conversions in force are those of the library entry last switched to, or
            // those the app was launched with: no other key touches them.
            let expected = match controls.library_index {
                Some(index) => library[index].rules.conversions().cloned(),
                None => launched.clone(),
            };
            assert_eq!(rules.conversions(), expected.as_ref(), "{context}");
            if controls.library_index != index_before {
                switches += 1;
            }
            with_conversions += usize::from(expected.is_some());
            if let Some(set) = &expected {
                assert!(rules.params().r_attract >= set.radius(), "{context}");
            }
            if let Some(pinned) = &state.rules {
                assert_eq!(pinned, rules, "{context}");
            }
            // The draw is always the run's seed.
            assert_eq!(state.sim.chance_seed(), state.seed, "{context}");
            // Particles stay sound and inside the colour count.
            let particles = state.sim.particles();
            assert_eq!(particles.len(), 200, "{context}");
            assert!(
                particles
                    .colours()
                    .iter()
                    .all(|c| usize::from(*c) < rules.colours()),
                "{context}"
            );
            assert!(
                particles.positions().iter().all(|p| p.is_finite()),
                "{context}"
            );
            assert!(
                particles.velocities().iter().all(|v| v.is_finite()),
                "{context}"
            );
            if state.generation == generation && particles.colours() != before.as_slice() {
                colour_changes += 1;
                assert!(
                    expected.is_some(),
                    "{context}: a colour changed without conversions"
                );
            }
            before = particles.colours().to_vec();

            // The panel has the block exactly when there are conversions.
            let text = text_of(&panel_model(state, controls));
            assert_eq!(
                text.contains("\nconversion  radius "),
                expected.is_some(),
                "{context}"
            );

            // Every save holds the rule set in force, conversions included.
            let saved = host.saved();
            if saved.len() > saves_seen {
                saves_seen = saved.len();
                let (name, text) = saved.last().unwrap();
                let file = gameofme_rules::parse(text).unwrap_or_else(|e| panic!("{context}: {e}"));
                assert_eq!(&file.rules, rules, "{context}: {name}");
                assert_eq!(
                    text.contains("\n[conversion]\n"),
                    expected.is_some(),
                    "{context}"
                );
                let version = if expected.is_some() { 2 } else { 1 };
                assert!(
                    text.contains(&format!("\nformat = {version}\n")),
                    "{context}"
                );
            }
        }
        println!(
            "start {sequence_seed}: {saves_seen} saves, {switches} library switches, \
             {with_conversions} frames with conversions, {colour_changes} frames in which a colour changed"
        );
        assert!(saves_seen > 20 && switches > 30 && with_conversions > 400 && colour_changes > 100);
    }
}

// ---------------------------------------------------------------------------------------
// r_attract against the contact radius, through the keys
// ---------------------------------------------------------------------------------------

/// Puts the cursor on `r_attract` and returns its value after each press of `keys`.
fn press_down(app: &mut App, keys: &[KeyCode], presses: usize) -> Vec<f32> {
    if controls(app).cursor != Target::Param(ParamField::RAttract) {
        tap(app, &[KeyCode::Tab]);
        tap(app, &[KeyCode::ArrowDown]);
        tap(app, &[KeyCode::ArrowDown]);
    }
    assert_eq!(controls(app).cursor, Target::Param(ParamField::RAttract));
    (0..presses)
        .map(|_| {
            tap(app, keys);
            state(app).sim.rules().params().r_attract
        })
        .collect()
}

#[test]
fn r_attract_goes_down_to_the_larger_of_r_peak_and_the_contact_radius_and_no_further() {
    let coarse: &[KeyCode] = &[KeyCode::Minus];
    let fine: &[KeyCode] = &[KeyCode::ShiftLeft, KeyCode::Minus];
    // (contact radius, values after 7 coarse presses, values after 7 fine presses from 55).
    // r_peak is 50 and r_attract starts at 75.
    let just_above = f32::from_bits(50.0f32.to_bits() + 1);
    let cases: [(f32, [f32; 7], [f32; 7]); 6] = [
        (
            49.5,
            [70.0, 65.0, 60.0, 55.0, 50.0, 50.0, 50.0],
            [54.0, 53.0, 52.0, 51.0, 50.0, 50.0, 50.0],
        ),
        (
            50.0,
            [70.0, 65.0, 60.0, 55.0, 50.0, 50.0, 50.0],
            [54.0, 53.0, 52.0, 51.0, 50.0, 50.0, 50.0],
        ),
        (
            just_above,
            [70.0, 65.0, 60.0, 55.0, just_above, just_above, just_above],
            [54.0, 53.0, 52.0, 51.0, just_above, just_above, just_above],
        ),
        (
            50.5,
            [70.0, 65.0, 60.0, 55.0, 50.5, 50.5, 50.5],
            [54.0, 53.0, 52.0, 51.0, 50.5, 50.5, 50.5],
        ),
        (62.0, [70.0, 65.0, 62.0, 62.0, 62.0, 62.0, 62.0], [62.0; 7]),
        (
            0.0,
            [70.0, 65.0, 60.0, 55.0, 50.0, 50.0, 50.0],
            [54.0, 53.0, 52.0, 51.0, 50.0, 50.0, 50.0],
        ),
    ];
    for (radius, after_coarse, after_fine) in cases {
        for (keys, expected, start) in [
            (coarse, after_coarse, 75.0),
            (fine, after_fine, 55.0f32.max(radius)),
        ] {
            let rules = cycle_with(
                Params {
                    r_attract: start,
                    ..Params::default()
                },
                radius,
                0.5,
            );
            let conversions = rules.conversions().unwrap().clone();
            let mut app = headless(
                dense(),
                Box::new(MemoryHost::default()),
                Some((rules, "t".into())),
                Vec::new(),
            );
            let values = press_down(&mut app, keys, 7);
            assert_eq!(values, expected, "contact radius {radius}, keys {keys:?}");
            assert_eq!(state(&app).sim.rules().conversions(), Some(&conversions));
            let limit = 50.0f32.max(radius);
            // Since 2026-12-17 a stop at a contact radius above `r_peak` (50) says so; a
            // stop at `r_peak` reads as it always did.
            let reason = if radius > 50.0 {
                " (the conversion radius)"
            } else {
                ""
            };
            assert_eq!(
                controls(&app).status,
                format!("r_attract stays at {limit:?}{reason}"),
                "contact radius {radius}"
            );
            assert!(
                !controls(&app).status.contains("must be"),
                "a core refusal reached the status line"
            );
            // The simulation kept running through all of it, and the way up is open.
            assert_eq!(state(&app).generation, 0);
            tap(&mut app, &[KeyCode::Equal]);
            assert_eq!(
                state(&app).sim.rules().params().r_attract,
                (limit / 5.0).floor() * 5.0 + 5.0
            );
            assert_eq!(state(&app).sim.rules().conversions(), Some(&conversions));
        }
    }
}

#[test]
fn a_loaded_rule_set_whose_r_attract_equals_the_contact_radius_cannot_go_down_and_is_not_edited() {
    for step_keys in [
        &[KeyCode::Minus][..],
        &[KeyCode::ShiftLeft, KeyCode::Minus][..],
    ] {
        let rules = cycle_with(Params::default(), 75.0, 0.5);
        let mut app = headless(
            dense(),
            Box::new(MemoryHost::default()),
            Some((rules.clone(), "edge".into())),
            library(),
        );
        assert_eq!(press_down(&mut app, step_keys, 3), [75.0; 3]);
        assert_eq!(state(&app).sim.rules(), &rules);
        assert_eq!(
            controls(&app).status,
            "r_attract stays at 75.0 (the conversion radius)"
        );
        assert!(
            !controls(&app).edited,
            "a press at the limit is not an edit"
        );
        // So the library key is not guarded.
        tap(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(controls(&app).library_index, Some(0));
        assert_ne!(controls(&app).status, UNSAVED_STATUS);
    }

    // r_peak can still come up to r_attract, and r_repel to r_peak, with the radius at 75.
    let rules = cycle_with(Params::default(), 75.0, 0.5);
    let mut current = rules.clone();
    for _ in 0..10 {
        current = nudge(
            &current,
            Target::Param(ParamField::RPeak),
            Direction::Up,
            Step::Coarse,
        )
        .unwrap();
    }
    assert_eq!(current.params().r_peak, 75.0);
    assert_eq!(current.conversions(), rules.conversions());

    // Far above the cap: a loaded r_attract of 1e30 with the contact radius at 5e29 comes
    // down to the contact radius, not to the cap of 300 below it, and never panics.
    let huge = cycle_with(
        Params {
            r_attract: 1e30,
            ..Params::default()
        },
        5e29,
        0.5,
    );
    for step in [Step::Coarse, Step::Fine] {
        let down = nudge(
            &huge,
            Target::Param(ParamField::RAttract),
            Direction::Down,
            step,
        )
        .unwrap();
        assert_eq!(down.params().r_attract, 5e29);
        assert_eq!(
            nudge(
                &down,
                Target::Param(ParamField::RAttract),
                Direction::Down,
                step
            )
            .unwrap(),
            down
        );
        assert_eq!(
            nudge(
                &down,
                Target::Param(ParamField::RAttract),
                Direction::Up,
                step
            )
            .unwrap(),
            down
        );
    }
    // Between the cap and r_attract: 400 under 500.
    let above = cycle_with(
        Params {
            r_attract: 500.0,
            ..Params::default()
        },
        400.0,
        0.5,
    );
    let mut current = above.clone();
    for _ in 0..30 {
        current = nudge(
            &current,
            Target::Param(ParamField::RAttract),
            Direction::Down,
            Step::Coarse,
        )
        .unwrap();
    }
    assert_eq!(current.params().r_attract, 400.0);
    // Zero everywhere, and a negative-zero radius.
    for radius in [0.0, -0.0] {
        let zero = cycle_with(
            Params {
                r_repel: 0.0,
                r_peak: 0.0,
                r_attract: 0.0,
                ..Params::default()
            },
            radius,
            0.5,
        );
        for field in ParamField::ALL {
            for direction in [Direction::Up, Direction::Down] {
                for step in [Step::Coarse, Step::Fine] {
                    let after = nudge(&zero, Target::Param(field), direction, step).unwrap();
                    assert_eq!(after.conversions(), zero.conversions());
                }
            }
        }
    }
}

#[test]
fn every_parameter_to_both_limits_and_every_weight_keep_the_conversions() {
    let rules = many(9);
    let conversions = rules.conversions().unwrap().clone();
    let mut app = headless(
        dense(),
        Box::new(MemoryHost::default()),
        Some((rules, "many".into())),
        Vec::new(),
    );
    tap(&mut app, &[KeyCode::Tab]);
    for field in ParamField::ALL {
        assert_eq!(controls(&app).cursor, Target::Param(field));
        for keys in [
            &[KeyCode::Equal][..],
            &[KeyCode::Minus][..],
            &[KeyCode::ShiftLeft, KeyCode::Equal][..],
            &[KeyCode::ShiftLeft, KeyCode::Minus][..],
        ] {
            let mut last = f32::NAN;
            for press in 0..1_100 {
                tap(&mut app, keys);
                assert_eq!(
                    state(&app).sim.rules().conversions(),
                    Some(&conversions),
                    "{field:?}"
                );
                let value = field.get(state(&app).sim.rules().params());
                if value == last {
                    break;
                }
                assert!(
                    press < 1_099,
                    "{field:?} never reached a limit with {keys:?}"
                );
                last = value;
            }
            assert!(
                controls(&app).status.contains("stays at"),
                "{field:?}: {}",
                controls(&app).status
            );
        }
        tap(&mut app, &[KeyCode::ArrowDown]);
    }
    assert!(state(&app).sim.rules().params().r_attract >= conversions.radius());
    tap(&mut app, &[KeyCode::Tab]);
    for _ in 0..4 {
        for _ in 0..4 {
            for _ in 0..25 {
                tap(&mut app, &[KeyCode::Equal]);
            }
            tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Minus]);
            assert_eq!(state(&app).sim.rules().conversions(), Some(&conversions));
            tap(&mut app, &[KeyCode::ArrowRight]);
        }
        tap(&mut app, &[KeyCode::ArrowDown]);
        for _ in 0..4 {
            tap(&mut app, &[KeyCode::ArrowLeft]);
        }
    }
    assert_eq!(state(&app).generation, 0, "nudges never rebuild");
    assert!(state(&app).sim.step_count() > 1_000);
}

// ---------------------------------------------------------------------------------------
// the panel
// ---------------------------------------------------------------------------------------

#[test]
fn the_panel_block_for_seven_or_more_rules_and_for_256_colours() {
    // Seven rules: six lines and "+ 1 more".
    for (count, more) in [
        (6, None),
        (7, Some("   + 1 more")),
        (9, Some("   + 3 more")),
        (16, Some("   + 10 more")),
    ] {
        let rules = many(count);
        let app = headless(
            dense(),
            Box::new(MemoryHost::default()),
            Some((rules, "many".into())),
            Vec::new(),
        );
        let lines = block(&text_of(&model(&app)));
        let mut expected = vec![
            "conversion  radius 12.5".to_owned(),
            "   0 + 0 -> 1   p 0.0625".to_owned(),
            "   0 + 1 -> 2   p 0.125".to_owned(),
            "   0 + 2 -> 3   p 0.1875".to_owned(),
            "   0 + 3 -> 0   p 0.25".to_owned(),
            "   1 + 0 -> 1   p 0.3125".to_owned(),
            "   1 + 1 -> 2   p 0.375".to_owned(),
        ];
        expected.extend(more.map(str::to_owned));
        assert_eq!(lines, expected, "{count} rules");
    }

    // 256 colours: the numbers are the rules', each in its own species colour.
    let mut app = headless(
        dense(),
        Box::new(MemoryHost::default()),
        Some((wide(), "wide".into())),
        Vec::new(),
    );
    let model = model(&app);
    let text = text_of(&model);
    assert_eq!(
        block(&text),
        [
            "conversion  radius 30",
            "   255 + 248 -> 247   p 0.25",
            "   254 + 249 -> 247   p 0.25",
            "   253 + 250 -> 247   p 0.25",
            "   252 + 251 -> 247   p 0.25",
            "   251 + 252 -> 247   p 0.25",
            "   250 + 253 -> 247   p 0.25",
            "   + 2 more",
        ]
    );
    let start = model
        .spans
        .iter()
        .position(|span| span.text.contains("conversion  radius"))
        .unwrap();
    let species: Vec<(String, u8)> = model.spans[start..]
        .iter()
        .filter_map(|span| match span.style {
            SpanStyle::Species(colour) => Some((span.text.clone(), colour)),
            _ => None,
        })
        .collect();
    let expected: Vec<(String, u8)> = [
        255u8, 248, 247, 254, 249, 247, 253, 250, 247, 252, 251, 247, 251, 252, 247, 250, 253, 247,
    ]
    .iter()
    .map(|colour| (colour.to_string(), *colour))
    .collect();
    assert_eq!(species, expected);
    assert!(text.is_ascii());
    assert_eq!(drawn_text(&mut app), text, "what is drawn is the model");
    let widest = text.lines().map(str::len).max().unwrap();
    println!(
        "256 colours: {} lines, widest {widest}",
        text.lines().count()
    );
}

#[test]
fn the_panel_is_the_same_from_frame_to_frame_while_colours_change() {
    let rules = cycle_with(Params::default(), 30.0, 1.0);
    let mut app = headless(
        dense(),
        Box::new(MemoryHost::default()),
        Some((rules, "cycle".into())),
        Vec::new(),
    );
    let first = model(&app);
    let first_drawn = drawn_text(&mut app);
    assert_eq!(first_drawn, text_of(&first));
    let mut changed = 0;
    let mut before = colours(&app);
    for frame in 0..300 {
        app.update();
        let now = colours(&app);
        changed += usize::from(now != before);
        before = now;
        assert_eq!(model(&app), first, "frame {frame}");
        assert_eq!(drawn_text(&mut app), first_drawn, "frame {frame}");
    }
    assert_eq!(state(&app).sim.step_count(), 300);
    assert!(changed > 100, "colours changed in only {changed} frames");
}

#[test]
fn awkward_radii_and_probabilities_in_the_panel_are_recorded() {
    // Not judged: recorded so that a person knows what the panel prints for them.
    let set = ConversionSet::new(
        -0.0,
        vec![
            rule(0, 1, 0, -0.0),
            rule(1, 2, 1, 1e-40),
            rule(2, 0, 2, 0.1 + 0.2),
            rule(0, 0, 1, 1.0),
        ],
    )
    .unwrap();
    let rules = three(Params::default())
        .with_conversions(Some(set))
        .unwrap();
    let app = headless(
        dense(),
        Box::new(MemoryHost::default()),
        Some((rules, "odd".into())),
        Vec::new(),
    );
    let lines = block(&text_of(&model(&app)));
    for line in &lines {
        println!("{line}");
    }
    assert_eq!(lines[0], "conversion  radius -0");
    assert_eq!(lines[1], "   0 + 1 -> 0   p -0");
    assert_eq!(
        lines[2],
        "   1 + 2 -> 1   p 0.0000000000000000000000000000000000000001"
    );
    assert_eq!(lines[3], "   2 + 0 -> 2   p 0.3");
    assert_eq!(lines[4], "   0 + 0 -> 1   p 1");
}

// ---------------------------------------------------------------------------------------
// the unsaved-edits guard
// ---------------------------------------------------------------------------------------

#[test]
fn the_unsaved_edits_guard_works_the_same_with_conversions() {
    let host = MemoryHost::default();
    let mut app = headless(dense(), Box::new(host.clone()), None, library());
    tap(&mut app, &[KeyCode::BracketRight]);
    tap(&mut app, &[KeyCode::BracketRight]);
    assert_eq!(
        controls(&app).origin,
        Origin::Named {
            name: "cycle".into()
        }
    );
    let conversions = cycle().conversions().cloned();
    assert_eq!(state(&app).sim.rules().conversions(), conversions.as_ref());

    // Each round edits a different number of steps: an edit that lands on a rule set already
    // saved in an earlier round is, correctly, not unsaved.
    for (round, discarding) in [KeyCode::KeyN, KeyCode::BracketRight, KeyCode::BracketLeft]
        .into_iter()
        .enumerate()
    {
        // Back to a clean cycle.
        while controls(&app).library_index != Some(1)
            || controls(&app).origin
                != (Origin::Named {
                    name: "cycle".into(),
                })
            || controls(&app).edited
        {
            tap(&mut app, &[KeyCode::BracketRight]);
        }
        for _ in 0..=round {
            tap(&mut app, &[KeyCode::Equal]);
        }
        assert!(controls(&app).edited);
        let edited = state(&app).sim.rules().clone();
        assert_eq!(edited.conversions(), conversions.as_ref());
        let generation = state(&app).generation;

        // First press: a warning, and nothing else.
        tap(&mut app, &[discarding]);
        assert_eq!(controls(&app).status, UNSAVED_STATUS, "{discarding:?}");
        assert_eq!(state(&app).sim.rules(), &edited);
        assert_eq!(state(&app).generation, generation);

        // Another key drops the warning; the edit and the conversions stay.
        tap(&mut app, &[KeyCode::Space]);
        assert_ne!(controls(&app).status, UNSAVED_STATUS);
        tap(&mut app, &[KeyCode::Space]);
        assert_eq!(state(&app).sim.rules(), &edited);

        // Saved: the key goes through at once.
        let saves = host.saved().len();
        tap(&mut app, &[KeyCode::KeyS]);
        assert_eq!(host.saved().len(), saves + 1);
        let (_, text) = host.saved().pop().unwrap();
        assert_eq!(gameofme_rules::parse(&text).unwrap().rules, edited);
        assert!(text.contains("then edited by hand"));
        tap(&mut app, &[discarding]);
        assert_ne!(controls(&app).status, UNSAVED_STATUS, "{discarding:?}");
        assert_eq!(state(&app).generation, generation + 1);
        if discarding == KeyCode::KeyN {
            // New weights, the same conversions.
            assert_ne!(state(&app).sim.rules().matrix(), edited.matrix());
            assert_eq!(state(&app).sim.rules().conversions(), conversions.as_ref());
        }

        // Unsaved, pressed twice: discards.
        while controls(&app).library_index != Some(1)
            || controls(&app).origin
                != (Origin::Named {
                    name: "cycle".into(),
                })
            || controls(&app).edited
        {
            tap(&mut app, &[KeyCode::BracketRight]);
        }
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Minus]);
        let generation = state(&app).generation;
        tap(&mut app, &[discarding]);
        assert_eq!(controls(&app).status, UNSAVED_STATUS);
        tap(&mut app, &[discarding]);
        assert_eq!(state(&app).generation, generation + 1);
        assert!(!controls(&app).edited);
    }
}

// ---------------------------------------------------------------------------------------
// histories
// ---------------------------------------------------------------------------------------

#[test]
fn shift_r_replays_colours_step_for_step_and_r_does_not() {
    let rules = cycle();
    let config = dense();
    let mut app = headless(
        config,
        Box::new(MemoryHost::default()),
        Some((rules.clone(), "cycle".into())),
        Vec::new(),
    );
    let steps = 150;
    let run = |app: &mut App| -> Vec<Vec<u8>> {
        let mut history = vec![colours(app)];
        for _ in 0..steps {
            app.update();
            history.push(colours(app));
        }
        history
    };
    let direct = |seed: u64| -> Vec<Vec<u8>> {
        let mut sim = from_seed(&config, &rules, seed);
        let mut history = vec![sim.particles().colours().to_vec()];
        for _ in 0..steps {
            sim.step();
            history.push(sim.particles().colours().to_vec());
        }
        history
    };
    let first = run(&mut app);
    assert_eq!(first, direct(7));
    assert_ne!(first[0], first[steps], "nothing converted");

    // The frame that handles the key takes no step of the old simulation into the new one:
    // `restart_on_key` runs in Update, after FixedUpdate.
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
    assert_eq!(state(&app).sim.step_count(), 0);
    assert_eq!(state(&app).seed, 7);
    assert_eq!(run(&mut app), first, "Shift+R replays");
    tap(&mut app, &[KeyCode::ShiftRight, KeyCode::KeyR]);
    assert_eq!(run(&mut app), first, "and again");

    tap(&mut app, &[KeyCode::KeyR]);
    assert_eq!(state(&app).seed, 8);
    let second = run(&mut app);
    assert_eq!(second, direct(8));
    assert_ne!(second, first);
    // The same spawn with seed 7's draw is yet another history: `R` changes the draw too,
    // not only the positions.
    let mut mixed = from_seed(&config, &rules, 8).with_chance_seed(7);
    for _ in 0..steps {
        mixed.step();
    }
    assert_ne!(mixed.particles().colours(), second[steps].as_slice());

    // Paused: Shift+R gives step 0 again and stays paused.
    tap(&mut app, &[KeyCode::Space]);
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
    assert!(state(&app).paused);
    assert_eq!(colours(&app), second[0]);
    for (step, expected) in second.iter().enumerate().take(21).skip(1) {
        tap(&mut app, &[KeyCode::Period]);
        assert_eq!(&colours(&app), expected, "single step {step}");
    }
}

#[test]
fn pause_single_step_resume_and_a_nudge_mid_run_equal_the_core_stepped_directly() {
    let rules = cycle();
    let config = dense();
    let mut app = headless(
        config,
        Box::new(MemoryHost::default()),
        Some((rules.clone(), "cycle".into())),
        Vec::new(),
    );
    let mut twin = from_seed(&config, &rules, SEED);
    let same = |app: &App, twin: &Simulation, context: &str| {
        let state = state(app);
        assert_eq!(state.sim.step_count(), twin.step_count(), "{context}");
        assert_eq!(state.sim.particles(), twin.particles(), "{context}");
        assert_eq!(state.sim.rules(), twin.rules(), "{context}");
    };
    same(&app, &twin, "spawn");
    for _ in 0..30 {
        app.update();
        twin.step();
        same(&app, &twin, "running");
    }
    // Pause: the frame of the key press still steps once (FixedUpdate runs before Update).
    tap(&mut app, &[KeyCode::Space]);
    twin.step();
    same(&app, &twin, "the frame that paused");
    for _ in 0..10 {
        app.update();
        same(&app, &twin, "paused");
    }
    for _ in 0..15 {
        tap(&mut app, &[KeyCode::Period]);
        twin.step();
        same(&app, &twin, "single step");
    }
    // A nudge while paused: applied to the twin with `set_rules` at the same step.
    tap(&mut app, &[KeyCode::Equal]);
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
    assert_eq!(nudged.conversions(), rules.conversions());
    twin.set_rules(nudged.clone()).unwrap();
    same(&app, &twin, "nudged while paused");
    tap(&mut app, &[KeyCode::Space]);
    same(&app, &twin, "the frame that resumed takes no step");
    for _ in 0..30 {
        app.update();
        twin.step();
        same(&app, &twin, "resumed");
    }
    // A nudge while running: the frame steps with the old rules, then the rules change.
    tap(&mut app, &[KeyCode::Tab]);
    twin.step();
    tap(&mut app, &[KeyCode::ArrowDown]);
    twin.step();
    tap(&mut app, &[KeyCode::ArrowDown]);
    twin.step();
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Minus]);
    twin.step();
    let lowered = nudge(
        &nudged,
        Target::Param(ParamField::RAttract),
        Direction::Down,
        Step::Fine,
    )
    .unwrap();
    assert_eq!(lowered.params().r_attract, 74.0);
    twin.set_rules(lowered).unwrap();
    same(&app, &twin, "nudged while running");
    for _ in 0..60 {
        app.update();
        twin.step();
        same(&app, &twin, "after the running nudge");
    }
    assert_eq!(state(&app).generation, 0);
    assert_eq!(state(&app).sim.chance_seed(), SEED);
}

#[test]
fn from_random_rules_a_switch_to_a_converting_entry_and_back_equals_from_seed_each_time() {
    let config = dense();
    let library = library();
    let mut app = headless(
        config,
        Box::new(MemoryHost::default()),
        None,
        library.clone(),
    );
    for _ in 0..25 {
        app.update();
    }
    tap(&mut app, &[KeyCode::KeyR]);
    assert_eq!(state(&app).seed, 8);
    for round in 0..14 {
        let key = if round % 3 == 2 {
            KeyCode::BracketLeft
        } else {
            KeyCode::BracketRight
        };
        tap(&mut app, &[key]);
        let index = controls(&app).library_index.unwrap();
        let rules = &library[index].rules;
        let mut twin = from_seed(&config, rules, 8);
        assert_eq!(state(&app).sim.rules(), rules);
        assert_eq!(
            state(&app).sim.particles(),
            twin.particles(),
            "{}",
            library[index].name
        );
        for step in 0..40 {
            app.update();
            twin.step();
            assert_eq!(
                state(&app).sim.particles(),
                twin.particles(),
                "{} step {step}",
                library[index].name
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// the real host: --rules, the library directory and S, on files
// ---------------------------------------------------------------------------------------

struct NativeWith {
    args: Vec<String>,
    native: NativeHost,
}

impl Host for NativeWith {
    fn args(&self) -> Result<Vec<String>, String> {
        Ok(self.args.clone())
    }
    fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String> {
        self.native.load_rules(value)
    }
    fn library(&self) -> Result<Vec<LibraryFile>, String> {
        self.native.library()
    }
    fn save(&self, base: &str, description: &str, rules: &RuleSet) -> Result<String, String> {
        self.native.save(base, description, rules)
    }
}

const PREDATORS: &str = r#"# Written by the verifier for milestone 7.
format = 2
name = "predators"
description = "Four colours; awkward numbers on purpose."

matrix = [
    [ 0.3,  0.6, -0.4,  0.123456789],
    [-0.4,  0.3,  0.6, -0.0],
    [ 0.6, -0.4,  0.3,  1e-40],
    [ 0.1,  0.2,  0.3,  0.4],
]

[params]
r_repel = 12.5
r_peak = 30
r_attract = 60.5
force_strength = 80.0
friction = 1.5
max_speed = 150.0

[conversion]
radius = 22.25
rules = [
    { by = 3, from = 0, to = 3, probability = 0.123456789 },
    { by = 0, from = 1, to = 0, probability = 1 },
    { by = 1, from = 2, to = 1, probability = 0.3 },
    { by = 2, from = 3, to = 2, probability = 0.05 },
    { by = 2, from = 2, to = 0, probability = 0.001 },
    { by = 0, from = 0, to = 1, probability = 0.0 },
    { by = 1, from = 1, to = 2, probability = 1e-40 },
    { by = 3, from = 3, to = 0, probability = -0.0 },
]
"#;

/// Loads a converting file with `--rules` through the native host, saves it with `S`
/// unedited and again after a nudge, and leaves the three files in
/// `target/verifier-m7/end-to-end/` for the runner (the verifier's report compares the
/// runner's output for the original and the unedited save).
#[test]
fn a_converting_file_goes_through_rules_flag_the_library_and_s_on_the_native_host() {
    let dir = scratch("end-to-end");
    let library_dir = dir.join("library");
    let save_dir = dir.join("saved");
    std::fs::create_dir_all(&library_dir).unwrap();
    let original = dir.join("predators.toml");
    std::fs::write(&original, PREDATORS).unwrap();
    std::fs::write(library_dir.join("b-predators.toml"), PREDATORS).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/sample.toml"),
        library_dir.join("a-sample.toml"),
    )
    .unwrap();
    std::fs::write(
        library_dir.join("c-old.toml"),
        PREDATORS.replace("format = 2", "format = 1"),
    )
    .unwrap();

    let host = NativeWith {
        args: vec![
            "42".into(),
            "--rules".into(),
            original.to_str().unwrap().into(),
        ],
        native: NativeHost {
            library_dir,
            save_dir: save_dir.clone(),
        },
    };
    let Launch::Run(setup) = setup_from_args(&host).unwrap() else {
        panic!("a run was asked for");
    };
    assert_eq!(setup.seed, 42);
    assert_eq!(setup.status, "library: 2 entries, 1 skipped");
    assert_eq!(setup.warnings.len(), 1);
    println!("skipped entry: {}", setup.warnings[0]);
    assert!(
        setup.warnings[0].contains("the [conversion] table needs `format = 2`"),
        "{}",
        setup.warnings[0]
    );
    assert!(setup.warnings[0].contains("c-old.toml"));
    let loaded = gameofme_rules::parse(PREDATORS).unwrap().rules;
    assert_eq!(setup.rules.as_ref().unwrap().0, loaded);
    assert_eq!(setup.library[1].rules, loaded);
    assert_eq!(loaded.conversions().unwrap().rules().len(), 8);

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
    add_game_headless(&mut app, *setup, Box::new(host));
    app.update();
    assert_eq!(state(&app).sim.rules(), &loaded);
    assert_eq!(state(&app).sim.chance_seed(), 42);
    assert_eq!(state(&app).sim.particles().len(), 1000);
    let lines = block(&text_of(&model(&app)));
    assert_eq!(lines[0], "conversion  radius 22.25");
    assert_eq!(lines[1], "   3 + 0 -> 3   p 0.12345679");
    assert_eq!(lines[7], "   + 2 more");

    // S, unedited.
    tap(&mut app, &[KeyCode::KeyS]);
    let first = save_dir.join("predators-001.toml");
    assert!(
        controls(&app).status.starts_with("saved "),
        "{}",
        controls(&app).status
    );
    let saved = gameofme_rules::load(&first).unwrap();
    assert_eq!(saved.name, "predators-001");
    assert_eq!(saved.rules, loaded);
    let bits = |rules: &RuleSet| -> Vec<u32> {
        let set = rules.conversions().unwrap();
        rules
            .matrix()
            .iter()
            .copied()
            .chain([set.radius()])
            .chain(set.rules().iter().map(|rule| rule.probability))
            .map(f32::to_bits)
            .collect()
    };
    assert_eq!(
        bits(&saved.rules),
        bits(&loaded),
        "negative zero and the subnormals survive the save"
    );

    // S again: nothing new. After a nudge: a second file, and the first is untouched.
    let text = std::fs::read_to_string(&first).unwrap();
    tap(&mut app, &[KeyCode::KeyS]);
    assert!(controls(&app).status.starts_with("already saved as"));
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Equal]);
    tap(&mut app, &[KeyCode::KeyS]);
    let second = gameofme_rules::load(&save_dir.join("predators-002.toml")).unwrap();
    assert_eq!(second.rules.conversions(), loaded.conversions());
    assert_ne!(second.rules.matrix(), loaded.matrix());
    assert_eq!(std::fs::read_to_string(&first).unwrap(), text);
    assert_eq!(std::fs::read_dir(&save_dir).unwrap().count(), 2);

    // The saved file, given back to `--rules`, is the same rule set.
    let again = NativeHost::default()
        .load_rules(first.to_str().unwrap())
        .unwrap();
    assert_eq!(again.0, loaded);
    assert_eq!(again.1, "predators-001");
}

/// [`add_game`] needs render resources the minimal plugins do not have; this adds the same
/// three plugins the tests of the crate use.
fn add_game_headless(app: &mut App, setup: crate::AppSetup, host: Box<dyn Host>) {
    let _ = add_game; // the full set is for a window
    let (rules, named) = setup.rules.unzip();
    app.insert_resource(HostRes(host)).add_plugins((
        SimPlugin {
            config: setup.config,
            seed: setup.seed,
            rules,
        },
        ControlsPlugin {
            seed: setup.seed,
            named,
            library: setup.library,
            status: setup.status,
            warnings: setup.warnings,
        },
        PanelPlugin,
    ));
}

/// Added after a mutation survived: only `r_attract` is limited by the contact radius.
/// `r_peak` and `r_repel` go below it freely (the core relates the radius to `r_attract`
/// alone).
#[test]
fn r_peak_and_r_repel_are_not_limited_by_the_contact_radius() {
    let rules = cycle_with(Params::default(), 49.5, 0.5);
    let down = |rules: &RuleSet, field| {
        nudge(rules, Target::Param(field), Direction::Down, Step::Coarse).unwrap()
    };
    let lower = down(&rules, ParamField::RPeak);
    assert_eq!(
        lower.params().r_peak,
        45.0,
        "r_peak goes below a contact radius of 49.5"
    );
    assert_eq!(lower.conversions(), rules.conversions());
    let mut lowest = lower;
    for _ in 0..20 {
        lowest = down(&lowest, ParamField::RPeak);
    }
    assert_eq!(lowest.params().r_peak, 25.0, "down to r_repel");
    for _ in 0..20 {
        lowest = down(&lowest, ParamField::RRepel);
        lowest = down(&lowest, ParamField::RPeak);
    }
    assert_eq!(
        (lowest.params().r_repel, lowest.params().r_peak),
        (0.0, 0.0)
    );
    assert_eq!(lowest.conversions(), rules.conversions());
}

// Added by the verifier for task 8: the real `cycle` entry and the three small fixes.
mod cycle_entry;
mod energy;
