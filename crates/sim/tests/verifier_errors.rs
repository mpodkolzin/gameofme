//! Verifier checks of the detailed errors and the stricter constructors (milestone 4, design
//! section 1.4): every error names the right field and value, the first failure is reported
//! in the documented order, and no input panics.

use gameofme_sim::{AllPairs, Params, Particles, Rng, RuleSet, SimError, Simulation, Vec2, World};

const DT: f32 = 1.0 / 60.0;
const LARGEST_SUBNORMAL: f32 = f32::from_bits(0x007F_FFFF);

type Setter = fn(&mut Params, f32);
const FIELDS: [(&str, Setter); 6] = [
    ("r_repel", |p, v| p.r_repel = v),
    ("r_peak", |p, v| p.r_peak = v),
    ("r_attract", |p, v| p.r_attract = v),
    ("force_strength", |p, v| p.force_strength = v),
    ("friction", |p, v| p.friction = v),
    ("max_speed", |p, v| p.max_speed = v),
];

fn zero_params() -> Params {
    let mut p = Params::default();
    for (_, set) in FIELDS {
        set(&mut p, 0.0);
    }
    p
}

/// The text `{:?}` gives for a float, which is what the messages promise to contain.
fn shown(value: f32) -> String {
    format!("{value:?}")
}

// --- World ---

#[test]
fn world_names_the_bad_size_and_its_value_for_every_hostile_input() {
    let bad_sizes = [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        -1.0,
        -f32::MIN_POSITIVE,
        f32::from_bits(1),
        -f32::from_bits(1),
        1.0e-40,
        LARGEST_SUBNORMAL,
        f32::MAX,
        f32::from_bits((f32::MAX / 4.0).to_bits() + 1),
    ];
    for bad in bad_sizes {
        for (width, height, name) in [(bad, 10.0, "width"), (10.0, bad, "height")] {
            let error = World::new(width, height).unwrap_err();
            assert!(
                matches!(error, SimError::InvalidWorld { field, value }
                    if field == name && value.to_bits() == bad.to_bits()),
                "{width:e} x {height:e}: {error:?}"
            );
            let message = error.to_string();
            assert!(message.contains(name), "{message}");
            assert!(message.contains(&shown(bad)), "{message}");
            let other = if name == "width" { "height" } else { "width" };
            assert!(!message.contains(other), "{message}");
        }
        // Both bad: the width is the one named, with the width's value.
        let error = World::new(bad, -7.0).unwrap_err();
        assert!(
            matches!(error, SimError::InvalidWorld { field: "width", value }
                if value.to_bits() == bad.to_bits()),
            "{error:?}"
        );
        let error = World::new(-7.0, bad).unwrap_err();
        assert_eq!(
            error,
            SimError::InvalidWorld {
                field: "width",
                value: -7.0
            }
        );
    }
    for good in [f32::MIN_POSITIVE, 1.0, 1600.0, f32::MAX / 4.0] {
        assert!(World::new(good, good).is_ok(), "{good:e}");
    }
}

// --- Params ---

#[test]
fn params_name_the_bad_field_and_its_value_for_every_hostile_input() {
    let bad_values = [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -1.0,
        -f32::MIN_POSITIVE,
        f32::from_bits(1),
        -f32::from_bits(1),
        1.0e-40,
        LARGEST_SUBNORMAL,
        -f32::MAX,
    ];
    for (name, set) in FIELDS {
        for bad in bad_values {
            for base in [Params::default(), zero_params()] {
                let mut p = base;
                set(&mut p, bad);
                let results = [
                    p.validate(),
                    RuleSet::new(1, vec![0.0], p).map(|_| ()),
                    RuleSet::random(3, p, &mut Rng::new(1)).map(|_| ()),
                ];
                for result in results {
                    let error = result.unwrap_err();
                    assert!(
                        matches!(error, SimError::InvalidParam { field, value }
                            if field == name && value.to_bits() == bad.to_bits()),
                        "{name} = {bad:e}: {error:?}"
                    );
                    let message = error.to_string();
                    assert!(
                        message.contains(&format!("parameter {name} is {}", shown(bad))),
                        "{message}"
                    );
                    for (other, _) in FIELDS {
                        if other != name {
                            assert!(!message.contains(other), "{message}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn params_report_the_earliest_bad_field_for_every_pair() {
    for (first, (first_name, set_first)) in FIELDS.iter().enumerate() {
        for (_, set_second) in &FIELDS[first + 1..] {
            let mut p = zero_params();
            // Different values, so naming the right field with the wrong value is caught.
            set_first(&mut p, -(first as f32) - 1.0);
            set_second(&mut p, f32::NAN);
            assert_eq!(
                p.validate(),
                Err(SimError::InvalidParam {
                    field: first_name,
                    value: -(first as f32) - 1.0
                })
            );
            let mut p = zero_params();
            set_first(&mut p, f32::INFINITY);
            set_second(&mut p, -2.0);
            assert_eq!(
                p.validate(),
                Err(SimError::InvalidParam {
                    field: first_name,
                    value: f32::INFINITY
                })
            );
        }
    }
}

#[test]
fn unordered_radii_carry_each_radius_under_its_own_name() {
    let cases = [
        (3.0, 2.0, 5.0),
        (1.0, 7.0, 6.0),
        (9.0, 8.0, 4.0),
        (5.0, 0.0, 0.0),
        (0.0, 5.0, 0.0),
        (f32::MAX, 1.0, f32::MIN_POSITIVE),
    ];
    for (r_repel, r_peak, r_attract) in cases {
        let p = Params {
            r_repel,
            r_peak,
            r_attract,
            ..Params::default()
        };
        let error = p.validate().unwrap_err();
        assert_eq!(
            error,
            SimError::UnorderedRadii {
                r_repel,
                r_peak,
                r_attract
            }
        );
        let message = error.to_string();
        for part in [
            format!("r_repel is {}", shown(r_repel)),
            format!("r_peak is {}", shown(r_peak)),
            format!("r_attract is {}", shown(r_attract)),
        ] {
            assert!(message.contains(&part), "{message:?} lacks {part:?}");
        }
        // A bad value anywhere wins over the ordering.
        let p = Params {
            max_speed: -1.0,
            ..p
        };
        assert_eq!(
            p.validate(),
            Err(SimError::InvalidParam {
                field: "max_speed",
                value: -1.0
            })
        );
    }
    // Equal radii are ordered.
    for r in [0.0, 1.0, f32::MAX] {
        let p = Params {
            r_repel: r,
            r_peak: r,
            r_attract: r,
            ..Params::default()
        };
        assert_eq!(p.validate(), Ok(()));
    }
}

// --- RuleSet ---

#[test]
fn rule_set_reports_colour_count_then_length_then_weight_then_params() {
    let bad_params = Params {
        friction: f32::NAN,
        ..Params::default()
    };

    // Everything wrong at once: the colour count wins.
    for colours in [0, 257, 1 << 32, usize::MAX / 2, usize::MAX] {
        assert_eq!(
            RuleSet::new(colours, vec![9.0; 3], bad_params),
            Err(SimError::InvalidColourCount { colours }),
        );
        let mut rng = Rng::new(5);
        let untouched = rng.clone();
        assert_eq!(
            RuleSet::random(colours, bad_params, &mut rng),
            Err(SimError::InvalidColourCount { colours }),
        );
        assert_eq!(
            rng, untouched,
            "a failed draw must not advance the generator"
        );
        let message = SimError::InvalidColourCount { colours }.to_string();
        assert!(message.contains(&colours.to_string()), "{message}");
    }

    // Wrong length, bad weights and bad parameters: the length wins.
    for (colours, len) in [(1, 0), (1, 2), (2, 3), (2, 5), (3, 0), (256, 65_535)] {
        let error = RuleSet::new(colours, vec![9.0; len], bad_params).unwrap_err();
        assert_eq!(error, SimError::InvalidMatrixLength { colours, len });
        let message = error.to_string();
        assert!(message.contains(&format!("{len} weights")), "{message}");
        assert!(message.contains(&format!("{colours} colours")), "{message}");
    }

    // Right length, a bad weight and bad parameters: the weight wins.
    let error = RuleSet::new(2, vec![0.0, 0.0, 2.0, 0.0], bad_params).unwrap_err();
    assert_eq!(
        error,
        SimError::InvalidWeight {
            subject: 1,
            other: 0,
            value: 2.0
        }
    );

    // Only the parameters are bad.
    let error = RuleSet::new(2, vec![0.0; 4], bad_params).unwrap_err();
    assert!(
        matches!(error, SimError::InvalidParam { field: "friction", value } if value.is_nan()),
        "{error:?}"
    );

    // A failed random draw for bad parameters must not advance the generator either.
    let mut rng = Rng::new(5);
    let untouched = rng.clone();
    assert!(RuleSet::random(6, bad_params, &mut rng).is_err());
    assert_eq!(rng, untouched);
}

#[test]
fn every_cell_of_a_non_square_looking_matrix_reports_its_own_row_and_column() {
    let bad_weights = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1.5,
        -1.5,
        f32::from_bits(1.0f32.to_bits() + 1),
        -f32::from_bits(1.0f32.to_bits() + 1),
        f32::MAX,
    ];
    for colours in [1usize, 2, 3, 7, 256] {
        let cells: Vec<(usize, usize)> = if colours == 256 {
            vec![(0, 0), (0, 255), (255, 0), (255, 255), (3, 200), (200, 3)]
        } else {
            (0..colours)
                .flat_map(|s| (0..colours).map(move |o| (s, o)))
                .collect()
        };
        for (subject, other) in cells {
            for bad in bad_weights {
                let mut matrix = vec![0.5; colours * colours];
                matrix[subject * colours + other] = bad;
                let error = RuleSet::new(colours, matrix, Params::default()).unwrap_err();
                assert!(
                    matches!(error, SimError::InvalidWeight { subject: s, other: o, value }
                        if s == subject && o == other && value.to_bits() == bad.to_bits()),
                    "({subject}, {other}) = {bad:e} of {colours}: {error:?}"
                );
                assert_eq!(
                    error.to_string(),
                    format!(
                        "matrix row {subject}, column {other} is {}; weights must be in [-1, 1]",
                        shown(bad)
                    )
                );
            }
        }
    }
}

#[test]
fn the_reported_cell_is_where_weight_reads_that_value() {
    // A valid asymmetric matrix fixes what "row" and "column" mean: weight(subject, other).
    let colours = 4;
    let matrix: Vec<f32> = (0..16).map(|k| k as f32 / 16.0).collect();
    let rules = RuleSet::new(colours, matrix.clone(), Params::default()).unwrap();
    for subject in 0..colours {
        for other in 0..colours {
            let mut broken = matrix.clone();
            let index = (0..16)
                .find(|&k| matrix[k] == rules.weight(subject as u8, other as u8))
                .unwrap();
            broken[index] = -3.0;
            assert_eq!(
                RuleSet::new(colours, broken, Params::default()),
                Err(SimError::InvalidWeight {
                    subject,
                    other,
                    value: -3.0
                })
            );
        }
    }
}

#[test]
fn with_several_bad_weights_the_row_major_first_is_reported_with_its_own_value() {
    let colours = 5;
    let mut rng = Rng::new(77);
    for _ in 0..500 {
        let mut matrix = vec![0.0; colours * colours];
        let bad_count = 2 + rng.next_below(4) as usize;
        let mut first = usize::MAX;
        for _ in 0..bad_count {
            let index = rng.next_below((colours * colours) as u32) as usize;
            // A distinct value per cell, so the value proves which cell was reported.
            matrix[index] = 2.0 + index as f32;
            first = first.min(index);
        }
        assert_eq!(
            RuleSet::new(colours, matrix, Params::default()),
            Err(SimError::InvalidWeight {
                subject: first / colours,
                other: first % colours,
                value: 2.0 + first as f32
            })
        );
    }
}

#[test]
fn weights_on_the_limits_are_accepted() {
    let rules = RuleSet::new(
        2,
        vec![1.0, -1.0, -0.0, f32::from_bits(1)],
        Params::default(),
    );
    assert!(rules.is_ok(), "{rules:?}");
}

// --- Particles and Simulation ---

#[test]
fn absurd_particle_counts_fail_without_panicking_or_drawing() {
    let world = World::new(100.0, 100.0).unwrap();
    // The first three overflow the size computation. The last two do not (2^53 and 2^62
    // bytes for the position array), so they reach the allocator, which must refuse.
    for count in [
        usize::MAX,
        usize::MAX / 2,
        usize::MAX / 8,
        1usize << 50,
        1usize << 59,
    ] {
        for colours in [1, 6, 256] {
            let mut rng = Rng::new(3);
            let untouched = rng.clone();
            let error = Particles::spawn_uniform(&world, count, colours, &mut rng).unwrap_err();
            assert_eq!(error, SimError::TooManyParticles { count });
            assert!(error.to_string().contains(&count.to_string()), "{error}");
            assert_eq!(rng, untouched);
        }
        let rules = RuleSet::new(1, vec![0.0], Params::default()).unwrap();
        assert_eq!(
            Simulation::from_seed(world, rules, count, DT, 1).map(|_| ()),
            Err(SimError::TooManyParticles { count })
        );
    }
    // A bad colour count is reported before the count is looked at.
    for colours in [0, 257, usize::MAX] {
        let mut rng = Rng::new(3);
        let untouched = rng.clone();
        assert_eq!(
            Particles::spawn_uniform(&world, usize::MAX, colours, &mut rng),
            Err(SimError::InvalidColourCount { colours })
        );
        assert_eq!(rng, untouched);
    }
}

#[test]
fn timestep_errors_carry_the_value_and_come_first() {
    let world = World::new(100.0, 100.0).unwrap();
    let rules = RuleSet::new(1, vec![0.0], Params::default()).unwrap();
    let bad_steps = [
        f32::NAN,
        -f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        -DT,
        -f32::MIN_POSITIVE,
        f32::from_bits(1),
        1.0e-40,
        LARGEST_SUBNORMAL,
    ];
    // A colour the one-colour rule set does not have, to show the timestep is checked first.
    let out_of_range = Particles::new(vec![Vec2::ZERO], vec![Vec2::ZERO], vec![200]).unwrap();
    for bad in bad_steps {
        let is_this_step = |error: &SimError| matches!(error, SimError::InvalidTimestep { value } if value.to_bits() == bad.to_bits());
        let errors = [
            Simulation::new(world, rules.clone(), Particles::default(), bad)
                .map(|_| ())
                .unwrap_err(),
            Simulation::new(world, rules.clone(), out_of_range.clone(), bad)
                .map(|_| ())
                .unwrap_err(),
            Simulation::with_search(
                world,
                rules.clone(),
                out_of_range.clone(),
                bad,
                AllPairs::default(),
            )
            .map(|_| ())
            .unwrap_err(),
            Simulation::from_seed(world, rules.clone(), 10, bad, 1)
                .map(|_| ())
                .unwrap_err(),
            // Before anything is allocated: an absurd count must not be reached.
            Simulation::from_seed(world, rules.clone(), usize::MAX, bad, 1)
                .map(|_| ())
                .unwrap_err(),
        ];
        for error in errors {
            assert!(is_this_step(&error), "dt {bad:e}: {error:?}");
            assert!(
                error
                    .to_string()
                    .contains(&format!("timestep is {}", shown(bad))),
                "{error}"
            );
        }
    }
    for good in [f32::MIN_POSITIVE, DT, 1.0e30, f32::MAX] {
        assert!(Simulation::from_seed(world, rules.clone(), 10, good, 1).is_ok());
    }
    assert_eq!(
        Simulation::new(world, rules, out_of_range, DT).map(|_| ()),
        Err(SimError::ColourOutOfRange)
    );
}

#[test]
fn from_seed_is_spawn_uniform_from_a_fresh_generator_for_many_seeds() {
    let worlds = [(1600.0, 900.0), (3.0, 10_000.0), (f32::MIN_POSITIVE, 1.0)];
    for (width, height) in worlds {
        let world = World::new(width, height).unwrap();
        for colours in [1usize, 3, 6, 256] {
            let matrix: Vec<f32> = (0..colours * colours)
                .map(|k| ((k % 21) as f32 - 10.0) / 10.0)
                .collect();
            let rules = RuleSet::new(colours, matrix, Params::default()).unwrap();
            for count in [0usize, 1, 2, 257] {
                for seed in [0, 1, 2, 42, u64::MAX - 1, u64::MAX] {
                    let mut rng = Rng::new(seed);
                    let particles =
                        Particles::spawn_uniform(&world, count, colours, &mut rng).unwrap();
                    let mut manual = Simulation::new(world, rules.clone(), particles, DT).unwrap();
                    let mut built =
                        Simulation::from_seed(world, rules.clone(), count, DT, seed).unwrap();
                    assert_eq!(built.particles().len(), count);
                    assert_eq!(built.step_count(), 0);
                    assert_eq!(built.rules(), &rules);
                    assert_eq!(built.world(), &world);
                    for _ in 0..3 {
                        let (a, b) = (built.particles(), manual.particles());
                        assert_eq!(a.colours(), b.colours());
                        let bits = |values: &[Vec2]| -> Vec<(u32, u32)> {
                            values
                                .iter()
                                .map(|v| (v.x.to_bits(), v.y.to_bits()))
                                .collect()
                        };
                        assert_eq!(bits(a.positions()), bits(b.positions()));
                        assert_eq!(bits(a.velocities()), bits(b.velocities()));
                        built.step();
                        manual.step();
                    }
                }
            }
        }
    }
}

#[test]
fn from_seed_gives_different_states_for_different_seeds_and_the_same_for_the_same() {
    let world = World::new(400.0, 300.0).unwrap();
    let rules = RuleSet::new(2, vec![0.5, -0.5, 0.25, 0.0], Params::default()).unwrap();
    let build = |seed| Simulation::from_seed(world, rules.clone(), 100, DT, seed).unwrap();
    assert_eq!(build(7).particles(), build(7).particles());
    let mut seen = Vec::new();
    for seed in 0..20 {
        let positions = build(seed).particles().positions().to_vec();
        assert!(
            !seen.contains(&positions),
            "seed {seed} repeats an earlier state"
        );
        seen.push(positions);
    }
}

// --- Messages ---

#[test]
fn every_message_says_what_is_wrong_and_what_is_allowed() {
    let cases: [(SimError, &[&str]); 8] = [
        (
            World::new(0.0, 1.0).unwrap_err(),
            &["width", "0.0", "greater than zero"],
        ),
        (
            Params {
                friction: -2.0,
                ..Params::default()
            }
            .validate()
            .unwrap_err(),
            &["friction", "-2.0", "not negative"],
        ),
        (
            Params {
                r_peak: 10.0,
                ..Params::default()
            }
            .validate()
            .unwrap_err(),
            &[
                "r_repel is 25.0",
                "r_peak is 10.0",
                "r_repel <= r_peak <= r_attract",
            ],
        ),
        (
            RuleSet::new(300, vec![], Params::default()).unwrap_err(),
            &["300", "between 1 and 256"],
        ),
        (
            RuleSet::new(3, vec![0.0; 8], Params::default()).unwrap_err(),
            &["8 weights", "3 colours", "3 x 3"],
        ),
        (
            RuleSet::new(2, vec![0.0, 0.0, 0.0, 7.0], Params::default()).unwrap_err(),
            &["row 1", "column 1", "7.0", "[-1, 1]"],
        ),
        (
            Simulation::from_seed(
                World::new(1.0, 1.0).unwrap(),
                RuleSet::new(1, vec![0.0], Params::default()).unwrap(),
                1,
                0.0,
                1,
            )
            .map(|_| ())
            .unwrap_err(),
            &["timestep", "0.0", "greater than zero"],
        ),
        (
            Particles::spawn_uniform(
                &World::new(1.0, 1.0).unwrap(),
                usize::MAX,
                1,
                &mut Rng::new(1),
            )
            .unwrap_err(),
            &["18446744073709551615", "particles"],
        ),
    ];
    for (error, parts) in cases {
        let message = error.to_string();
        for part in parts {
            assert!(message.contains(part), "{message:?} lacks {part:?}");
        }
    }
}
