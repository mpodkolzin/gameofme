//! The text at the top left: what runs, how fast, and the keys. `H` hides it.

use bevy::prelude::*;

use crate::state::{PottsState, PottsWrites};

/// The keys and what they do, for the readout and the help.
pub const KEYS: [(&str, &str); 11] = [
    ("Space", "pause or resume"),
    (".", "pause and take one step"),
    ("R", "restart, next seed"),
    ("Shift+R", "restart, same seed"),
    ("C", "1 or 50 cells, restart"),
    ("A", "Act on or off, restart"),
    ("= / -", "faster / slower"),
    ("H", "hide or show this text"),
    ("F", "reset the view"),
    ("left-drag", "pan"),
    ("scroll", "zoom"),
];

/// Font size of the text, in logical pixels. At this size it fits beside the grid in a window of
/// the default size.
const FONT_SIZE: f32 = 13.0;

/// Real seconds over which the rates are measured.
const RATE_INTERVAL_SECONDS: f32 = 0.5;

/// Everything the readout shows, apart from the keys.
#[derive(Debug, Clone, PartialEq)]
pub struct Readout {
    pub seed: u64,
    pub step: u64,
    pub cells: usize,
    pub act: bool,
    /// The chosen speed, in steps per second.
    pub speed: u32,
    /// The measured speed; `None` until it has been measured.
    pub steps_per_second: Option<f32>,
    pub frames_per_second: Option<f32>,
    pub paused: bool,
}

/// The lines of [`readout_text`].
const FIGURE_LINES: usize = 7;

/// The figures as [`FIGURE_LINES`] lines of text.
pub fn readout_text(readout: &Readout) -> String {
    let rate = |rate: Option<f32>| rate.map_or("-".to_owned(), |rate| format!("{rate:.0}"));
    format!(
        "seed      {}\n\
         step      {}{}\n\
         cells     {}\n\
         Act       {}\n\
         speed     {} steps/s\n\
         measured  {} steps/s\n\
         frames    {} fps",
        readout.seed,
        readout.step,
        if readout.paused { "  paused" } else { "" },
        readout.cells,
        if readout.act { "on" } else { "off" },
        readout.speed,
        rate(readout.steps_per_second),
        rate(readout.frames_per_second),
    )
}

/// The keys as lines of text, below as many empty lines as the figures take and one more. Laid
/// over the figures, the two texts look like one, with every line where one text would put it.
fn keys_text() -> String {
    let mut text = "\n".repeat(FIGURE_LINES);
    for (key, action) in KEYS {
        text.push_str(&format!("\n{key:<10}{action}"));
    }
    text
}

/// Measures the step rate and the frame rate over [`RATE_INTERVAL_SECONDS`].
#[derive(Default)]
struct Rates {
    /// The generation, speed and pause that the interval belongs to. When one changes, the steps
    /// counted so far say nothing about the new pace, and a new interval starts.
    run: Option<(u64, usize, bool)>,
    seconds: f32,
    frames: u32,
    /// The step count at the start of the interval.
    from_step: u64,
    steps_per_second: Option<f32>,
    frames_per_second: Option<f32>,
}

impl Rates {
    /// Counts one frame, which took `seconds`.
    fn count(&mut self, state: &PottsState, seconds: f32) {
        let step = state.potts.step_count();
        let run = Some((state.generation, state.speed, state.paused));
        if self.run != run {
            self.run = run;
            self.steps_per_second = state.paused.then_some(0.0);
        } else {
            self.seconds += seconds;
            self.frames += 1;
            if self.seconds < RATE_INTERVAL_SECONDS {
                return;
            }
            // Single steps during a pause are not a pace.
            if !state.paused {
                self.steps_per_second = Some((step - self.from_step) as f32 / self.seconds);
            }
            self.frames_per_second = Some(self.frames as f32 / self.seconds);
        }
        self.seconds = 0.0;
        self.frames = 0;
        self.from_step = step;
    }
}

/// Marks the box that holds the two texts. Hiding it hides both.
#[derive(Component)]
pub struct ReadoutRoot;

/// Marks the text with the figures. The keys are a text of their own, because a changed text is
/// laid out again as a whole and the figures change with every step.
#[derive(Component)]
struct FiguresText;

/// Spawns the readout and keeps it in step with [`PottsState`].
pub struct ReadoutPlugin;

impl Plugin for ReadoutPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_readout)
            .add_systems(Update, (toggle_readout, update_readout.after(PottsWrites)));
    }
}

fn spawn_readout(mut commands: Commands) {
    commands.spawn((
        ReadoutRoot,
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(8.0),
            top: Val::Px(8.0),
            display: Display::Grid,
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.7)),
        children![
            (FiguresText, readout_part(String::new())),
            readout_part(keys_text()),
        ],
    ));
}

/// One of the texts in the box. All share one grid cell, so they lie over each other and the box
/// fits the largest.
fn readout_part(text: String) -> impl Bundle {
    (
        Text(text),
        TextFont::from_font_size(FONT_SIZE),
        TextColor(Color::srgb(0.85, 0.86, 0.9)),
        TextLayout::new(Justify::Left, LineBreak::NoWrap),
        Node {
            grid_row: GridPlacement::start(1),
            grid_column: GridPlacement::start(1),
            // Here and not on the box, where it could round to another pixel at some scales.
            padding: UiRect::all(Val::Px(6.0)),
            ..default()
        },
    )
}

fn toggle_readout(
    keys: Res<ButtonInput<KeyCode>>,
    mut visibility: Single<&mut Visibility, With<ReadoutRoot>>,
) {
    if keys.just_pressed(KeyCode::KeyH) {
        **visibility = match **visibility {
            Visibility::Hidden => Visibility::Inherited,
            _ => Visibility::Hidden,
        };
    }
}

fn update_readout(
    time: Res<Time<Real>>,
    state: Res<PottsState>,
    mut text: Single<&mut Text, With<FiguresText>>,
    mut rates: Local<Rates>,
) {
    rates.count(&state, time.delta_secs());
    let wanted = readout_text(&Readout {
        seed: state.start.seed,
        step: state.potts.step_count(),
        cells: state.potts.cell_count(),
        act: state.start.act,
        speed: state.steps_per_second(),
        steps_per_second: rates.steps_per_second,
        frames_per_second: rates.frames_per_second,
        paused: state.paused,
    });
    // Compared first, so an unchanged text is not laid out again.
    if text.0 != wanted {
        text.0 = wanted;
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::camera::CameraPlugin;
    use bevy::image::TextureAtlasPlugin;
    use bevy::input::keyboard::{Key, KeyboardInput};
    use bevy::input::{ButtonState, InputPlugin};
    use bevy::input_focus::InputFocusPlugin;
    use bevy::mesh::MeshPlugin;
    use bevy::picking::DefaultPickingPlugins;
    use bevy::text::{TextLayoutInfo, TextPlugin};
    use bevy::time::TimeUpdateStrategy;
    use bevy::ui::{UiGlobalTransform, UiPlugin};
    use bevy::window::WindowResolution;

    use super::*;
    use crate::state::Start;
    use crate::testing::{headless, tap};

    /// The readout alone, with Bevy's text layout, in a window of the default size.
    fn laid_out(scale: f32) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: WindowResolution::new(1280, 720).with_scale_factor_override(scale),
                    ..default()
                }),
                ..default()
            },
            (InputPlugin, InputFocusPlugin, DefaultPickingPlugins),
            TransformPlugin,
            (ImagePlugin::default(), TextureAtlasPlugin, MeshPlugin),
            CameraPlugin,
            TextPlugin,
            UiPlugin,
            ReadoutPlugin,
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
        .insert_resource(PottsState::new(Start::default()).unwrap());
        app.world_mut().spawn(Camera2d);
        app
    }

    /// The entities of the figures and of the keys.
    fn parts(app: &mut App) -> [Entity; 2] {
        let world = app.world_mut();
        let mut query = world.query_filtered::<&Children, With<ReadoutRoot>>();
        let children = query.single(world).expect("exactly one readout");
        let parts = [children[0], children[1]];
        assert_eq!(children.len(), 2);
        assert!(world.entity(parts[0]).contains::<FiguresText>());
        parts
    }

    /// The top left corner and the size of a node, in physical pixels.
    fn area(app: &App, node: Entity) -> (Vec2, Vec2) {
        let node = app.world().entity(node);
        let size = node.get::<ComputedNode>().unwrap().size();
        let centre = node.get::<UiGlobalTransform>().unwrap().translation;
        (centre - size / 2.0, size)
    }

    /// Where each glyph of a text is drawn, in physical pixels, and its place in the font atlas.
    fn glyphs(app: &App, text: Entity) -> Vec<(Vec2, Rect)> {
        let corner = area(app, text).0;
        let node = app.world().entity(text);
        let inset = node
            .get::<ComputedNode>()
            .unwrap()
            .content_inset()
            .min_inset;
        let layout = node.get::<TextLayoutInfo>().unwrap();
        let glyphs = layout.glyphs.iter();
        glyphs
            .map(|glyph| (corner + inset + glyph.position, glyph.atlas_info.rect))
            .collect()
    }

    fn text(app: &mut App) -> String {
        let world = app.world_mut();
        let mut query = world.query_filtered::<&Text, With<FiguresText>>();
        query
            .single(world)
            .expect("exactly one text of figures")
            .0
            .clone()
    }

    /// The value on the line that starts with `label`.
    fn value(app: &mut App, label: &str) -> String {
        let text = text(app);
        let line = text.lines().find_map(|line| line.strip_prefix(label));
        line.unwrap_or_else(|| panic!("no {label} in {text}"))
            .trim()
            .to_owned()
    }

    #[test]
    fn the_figures_are_the_wanted_lines() {
        let mut readout = Readout {
            seed: 42,
            step: 1234,
            cells: 50,
            act: true,
            speed: 240,
            steps_per_second: Some(238.6),
            frames_per_second: Some(59.7),
            paused: false,
        };
        let running = readout_text(&readout);
        assert_eq!(
            running,
            "seed      42\n\
             step      1234\n\
             cells     50\n\
             Act       on\n\
             speed     240 steps/s\n\
             measured  239 steps/s\n\
             frames    60 fps"
        );
        assert_eq!(running.lines().count(), FIGURE_LINES);
        assert!(!running.contains("paused"));

        readout.act = false;
        readout.paused = true;
        readout.steps_per_second = None;
        let paused = readout_text(&readout);
        assert!(paused.contains("step      1234  paused\n"), "{paused}");
        assert!(paused.contains("Act       off\n"), "{paused}");
        assert!(paused.contains("measured  - steps/s\n"), "{paused}");
    }

    #[test]
    fn the_keys_follow_the_figures_after_one_empty_line() {
        let text = keys_text();
        let lines: Vec<&str> = text.split('\n').collect();
        let (above, keys) = lines.split_at(FIGURE_LINES + 1);
        assert!(above.iter().all(|line| line.is_empty()));
        assert_eq!(keys[0], "Space     pause or resume");
        let expected = KEYS.map(|(key, action)| format!("{key:<10}{action}"));
        assert_eq!(keys, expected);
    }

    #[test]
    fn the_two_texts_look_like_one() {
        for scale in [1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 3.0] {
            let mut app = laid_out(scale);
            app.update();
            // The reference: the same lines in one text, which has the box's place and padding.
            let lines = text(&mut app) + "\n\n" + keys_text().trim_start();
            let one = app.world_mut().spawn((
                Text(lines),
                TextFont::from_font_size(FONT_SIZE),
                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(8.0),
                    top: Val::Px(8.0),
                    padding: UiRect::all(Val::Px(6.0)),
                    ..default()
                },
            ));
            let one = one.id();
            app.update();

            let world = app.world_mut();
            let mut query = world.query_filtered::<Entity, With<ReadoutRoot>>();
            let root = query.single(world).unwrap();
            assert_eq!(area(&app, root), area(&app, one), "scale {scale}");
            let [figures, keys] = parts(&mut app).map(|part| glyphs(&app, part));
            assert!(figures.len() > 50 && keys.len() > 150, "nothing laid out");
            assert_eq!([figures, keys].concat(), glyphs(&app, one), "scale {scale}");
        }
    }

    #[test]
    fn a_step_lays_out_the_figures_and_not_the_keys() {
        let mut app = laid_out(2.0);
        app.update();
        app.update();
        let parts = parts(&mut app);
        let layouts = |app: &App| {
            parts.map(|part| {
                let part = app.world().entity(part);
                part.get_change_ticks::<TextLayoutInfo>().unwrap().changed
            })
        };
        let before = layouts(&app);
        app.world_mut().resource_mut::<PottsState>().potts.step();
        app.update();
        assert_eq!(value(&mut app, "step "), "1");
        let after = layouts(&app);
        assert_ne!(after[0], before[0], "the figures");
        assert_eq!(after[1], before[1], "the keys");
    }

    #[test]
    fn the_text_is_ascii_and_narrow_enough_to_stand_beside_the_grid() {
        let figures = readout_text(&Readout {
            seed: u64::MAX,
            step: 1_000_000_000,
            cells: 50,
            act: false,
            speed: 1920,
            steps_per_second: Some(1920.0),
            frames_per_second: Some(120.0),
            paused: true,
        });
        let text = figures + &keys_text();
        // The default font has no other characters.
        assert!(text.is_ascii());
        // 297 pixels are free on the left of the grid in a 1280x720 window.
        for line in text.lines() {
            assert!(line.len() <= 34, "{line}");
        }
    }

    #[test]
    fn the_readout_shows_the_state_and_the_measured_rates() {
        let mut app = headless(Start {
            seed: 5,
            ..Start::default()
        });
        app.world_mut().resource_mut::<PottsState>().speed = 1;
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            20,
        )));
        app.update();
        assert_eq!(value(&mut app, "seed "), "5");
        assert_eq!(value(&mut app, "measured "), "- steps/s");
        for _ in 0..60 {
            app.update();
        }
        let steps = app.world().resource::<PottsState>().potts.step_count();
        assert_eq!(value(&mut app, "step "), steps.to_string());
        assert_eq!(value(&mut app, "frames "), "50 fps");
        let rate = value(&mut app, "measured ");
        let rate: f32 = rate.strip_suffix(" steps/s").unwrap().parse().unwrap();
        assert!((rate - 120.0).abs() <= 2.5, "{rate}");

        // Another number of cells: the old rate is gone in the same frame.
        tap(&mut app, KeyCode::KeyC);
        assert_eq!(value(&mut app, "cells "), "50");
        assert_eq!(value(&mut app, "measured "), "- steps/s");
        tap(&mut app, KeyCode::KeyA);
        assert_eq!(value(&mut app, "Act "), "off");
        tap(&mut app, KeyCode::Equal);
        assert_eq!(value(&mut app, "speed "), "240 steps/s");

        tap(&mut app, KeyCode::Period);
        assert!(value(&mut app, "step ").ends_with("  paused"));
        for _ in 0..40 {
            tap(&mut app, KeyCode::Period);
        }
        assert_eq!(value(&mut app, "measured "), "0 steps/s");
        assert_eq!(value(&mut app, "frames "), "50 fps");
    }

    #[test]
    fn a_single_step_shows_its_number_in_the_same_frame() {
        let mut app = headless(Start::default());
        for step in 1..=3 {
            tap(&mut app, KeyCode::Period);
            assert_eq!(value(&mut app, "step "), format!("{step}  paused"));
        }
    }

    #[test]
    fn h_hides_and_shows_both_texts() {
        let mut app = laid_out(1.0);
        app.update();
        let parts = parts(&mut app);
        for visible in [true, false, true] {
            app.update();
            for part in parts {
                let part = app.world().entity(part);
                let shown = part.get::<InheritedVisibility>().unwrap().get();
                assert_eq!(shown, visible);
            }
            // As messages, because `InputPlugin` updates the pressed keys from them.
            for state in [ButtonState::Released, ButtonState::Pressed] {
                app.world_mut().write_message(KeyboardInput {
                    key_code: KeyCode::KeyH,
                    logical_key: Key::Character("h".into()),
                    state,
                    text: None,
                    repeat: false,
                    window: Entity::PLACEHOLDER,
                });
            }
        }
    }
}
