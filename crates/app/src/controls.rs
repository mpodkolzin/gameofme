//! The editing controls: every key maps to an [`Action`], and one function,
//! [`apply_action`], applies an action to the app's state.
//!
//! Nothing here touches a file, a path or an argument list: saving goes through the
//! [`Host`]. The rule set in force is always `state.sim.rules()`; this module holds no
//! weight or parameter of its own, and reaches the core only through
//! [`SimState::tweak_rules`] and [`SimState::replace_rules`].

use bevy::prelude::*;
use gameofme_sim::RuleSet;

use crate::edit::{self, Direction, ParamField, Step, Target};
use crate::host::{Host, HostRes};
use crate::simulation::{SimState, SimWrites, restart_on_key};

/// Where the rule set in force came from, before any edit by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// Random weights from `Rng::new(rule_seed)`.
    Random { rule_seed: u64 },
    /// A named rule set: a library entry or the `--rules` value. `name` is what the host
    /// called it.
    Named { name: String },
}

/// One rule set of the library, named by the host.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryEntry {
    pub name: String,
    pub rules: RuleSet,
}

/// The state of the controls. The rules themselves are not here: they are
/// `SimState::sim.rules()`.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Controls {
    pub origin: Origin,
    /// Whether a nudge has changed the rules since they came from `origin`.
    pub edited: bool,
    pub cursor: Target,
    /// Where the cursor goes on [`Action::ToggleFocus`]: its last place in the half of the
    /// panel (matrix or parameters) it is not in now.
    pub parked: Target,
    /// The seed of the last random draw of weights; [`Action::Randomise`] uses the next one.
    pub rule_seed: u64,
    pub library: Vec<LibraryEntry>,
    pub library_index: Option<usize>,
    /// The rules last saved and the label the host gave the save (natively, the path).
    pub last_saved: Option<(RuleSet, String)>,
    pub status: String,
    /// Whether the panel is shown.
    pub panel_visible: bool,
    /// A discarding action waiting for its second press.
    pub pending_discard: Option<Action>,
}

/// Everything the controls can be asked to do. A key press is one of these; so would be a
/// click in a later front end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Moves the cursor: `dx` along a matrix row (to another `other` colour), `dy` down the
    /// rows or the parameter list. Stops at the edges.
    MoveCursor { dx: i32, dy: i32 },
    /// Switches the cursor between the matrix and the parameters.
    ToggleFocus,
    /// Moves the value under the cursor one step.
    Nudge(Direction, Step),
    /// New random weights; the colour count, the parameters, the conversions, the energy
    /// rules and the adaptation are kept.
    /// Restarts at this seed.
    Randomise,
    /// The library entry this many places on, wrapping round; restarts at this seed.
    Library(i32),
    /// Saves the rule set in force through the host.
    Save,
    /// Hides or shows the panel.
    TogglePanel,
}

/// The status line after the first press of an action that would discard unsaved edits.
pub const UNSAVED_STATUS: &str = "unsaved edits: S saves, the same key again discards";

impl Controls {
    /// The controls at start-up. `named` is the name of the `--rules` value when there is
    /// one; without it the rules are the random ones of `seed`.
    pub fn new(
        seed: u64,
        named: Option<String>,
        library: Vec<LibraryEntry>,
        status: String,
    ) -> Self {
        Controls {
            origin: match named {
                Some(name) => Origin::Named { name },
                None => Origin::Random { rule_seed: seed },
            },
            edited: false,
            cursor: Target::Weight {
                subject: 0,
                other: 0,
            },
            parked: Target::Param(ParamField::RRepel),
            rule_seed: seed,
            library,
            library_index: None,
            last_saved: None,
            status,
            panel_visible: true,
            pending_discard: None,
        }
    }

    /// Whether the rules in force hold edits by hand that the last save does not have.
    fn has_unsaved_edits(&self, state: &SimState) -> bool {
        self.edited
            && self
                .last_saved
                .as_ref()
                .is_none_or(|(saved, _)| saved != state.sim.rules())
    }

    /// Brings both cursor places back inside a matrix of `colours` colours.
    fn clamp_cursor(&mut self, colours: usize) {
        let last = colours.saturating_sub(1);
        for target in [&mut self.cursor, &mut self.parked] {
            if let Target::Weight { subject, other } = target {
                *subject = (*subject).min(last);
                *other = (*other).min(last);
            }
        }
    }
}

/// The editing keys and their actions, in the order the actions are applied.
fn bindings(step: Step) -> [(KeyCode, Action); 12] {
    [
        (KeyCode::ArrowLeft, Action::MoveCursor { dx: -1, dy: 0 }),
        (KeyCode::ArrowRight, Action::MoveCursor { dx: 1, dy: 0 }),
        (KeyCode::ArrowUp, Action::MoveCursor { dx: 0, dy: -1 }),
        (KeyCode::ArrowDown, Action::MoveCursor { dx: 0, dy: 1 }),
        (KeyCode::Tab, Action::ToggleFocus),
        (KeyCode::Equal, Action::Nudge(Direction::Up, step)),
        (KeyCode::Minus, Action::Nudge(Direction::Down, step)),
        (KeyCode::KeyN, Action::Randomise),
        (KeyCode::BracketRight, Action::Library(1)),
        (KeyCode::BracketLeft, Action::Library(-1)),
        (KeyCode::KeyS, Action::Save),
        (KeyCode::KeyH, Action::TogglePanel),
    ]
}

/// The actions of the keys that went down this frame, in a fixed order. Holding a key gives
/// its action once. `Shift` with `=` or `-` selects the fine step.
pub fn actions_from_keys(keys: &ButtonInput<KeyCode>) -> Vec<Action> {
    let step = if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
        Step::Fine
    } else {
        Step::Coarse
    };
    bindings(step)
        .into_iter()
        .filter(|(key, _)| keys.just_pressed(*key))
        .map(|(_, action)| action)
        .collect()
}

/// The keys that only modify another key. Pressing one alone is not an action of any kind.
const MODIFIER_KEYS: [KeyCode; 8] = [
    KeyCode::ShiftLeft,
    KeyCode::ShiftRight,
    KeyCode::ControlLeft,
    KeyCode::ControlRight,
    KeyCode::AltLeft,
    KeyCode::AltRight,
    KeyCode::SuperLeft,
    KeyCode::SuperRight,
];

/// Whether a key went down this frame that is neither the key of `guarded` nor a modifier:
/// a key of another action, a run-control or camera key (`R`, `Space`, `.`, `F`), or a key
/// bound to nothing. Such a press means the user moved on from the unsaved-edits warning.
pub fn another_key_went_down(keys: &ButtonInput<KeyCode>, guarded: Action) -> bool {
    // The step does not matter: no nudge is ever guarded.
    let table = bindings(Step::Coarse);
    keys.get_just_pressed().any(|pressed| {
        let repeats = table
            .iter()
            .any(|(key, action)| key == pressed && *action == guarded);
        !repeats && !MODIFIER_KEYS.contains(pressed)
    })
}

/// Drops a pending discard, and the warning with it when the status line still shows it.
fn cancel_pending_discard(controls: &mut Controls) {
    controls.pending_discard = None;
    if controls.status == UNSAVED_STATUS {
        controls.status.clear();
    }
}

/// `index` moved by `delta` and kept in `0..=last`.
fn stepped(index: usize, delta: i32, last: usize) -> usize {
    let moved = index.min(last) as i64 + i64::from(delta);
    moved.clamp(0, last as i64) as usize
}

/// The value under the cursor, in words, for the status line.
fn describe(target: Target) -> String {
    match target {
        Target::Weight { subject, other } => {
            format!("force on colour {subject} from colour {other}")
        }
        Target::Param(field) => field.name().to_owned(),
    }
}

/// The value of `target` in `rules`, or `None` for a weight outside the matrix.
fn value_of(rules: &RuleSet, target: Target) -> Option<f32> {
    match target {
        Target::Weight { subject, other } => {
            let colours = rules.colours();
            (subject < colours && other < colours)
                .then(|| rules.matrix()[subject * colours + other])
        }
        Target::Param(field) => Some(field.get(rules.params())),
    }
}

/// The base of a save's file name: the origin's name in lower case with every character
/// outside `a-z`, `0-9` and `-` replaced by `-` (`rules` when the name is empty), or
/// `random-<rule_seed>`.
pub fn save_base(origin: &Origin) -> String {
    match origin {
        Origin::Random { rule_seed } => format!("random-{rule_seed}"),
        Origin::Named { name } if name.is_empty() => "rules".to_owned(),
        Origin::Named { name } => name
            .chars()
            .map(|c| c.to_ascii_lowercase())
            .map(|c| {
                if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect(),
    }
}

/// The description written into a saved file: where the rules came from, whether they were
/// edited, and the app's seed. No clock and nothing typed by the user.
///
/// `rules` is the rule set being saved. Random weights have no conversions, energy rules or
/// adaptation of their own, so a random origin with any of them is one where `N` kept those
/// parts of the rule set before it, and the description names each part that was kept: the
/// file name (`random-N-NNN.toml`) does not. The name of that earlier rule set is not kept,
/// so it is not given. A named origin's description is the same whatever the rule set holds.
pub fn save_description(origin: &Origin, edited: bool, seed: u64, rules: &RuleSet) -> String {
    let from = match origin {
        Origin::Random { rule_seed } => {
            let random = format!("random weights (rule seed {rule_seed})");
            let kept: Vec<&str> = [
                (rules.conversions().is_some(), "the conversions"),
                (rules.energy().is_some(), "the energy rules"),
                (rules.adaptation().is_some(), "the adaptation"),
            ]
            .into_iter()
            .filter_map(|(present, part)| present.then_some(part))
            .collect();
            match kept.split_last() {
                None => random,
                Some((last, rest)) => {
                    let list = if rest.is_empty() {
                        (*last).to_owned()
                    } else {
                        format!("{} and {last}", rest.join(", "))
                    };
                    format!("{random} with {list} of the rule set before them")
                }
            }
        }
        Origin::Named { name } => name.clone(),
    };
    let edited = if edited { ", then edited by hand" } else { "" };
    format!("Saved from the gameofme app. Started from {from}{edited}. App seed {seed}.")
}

/// The most characters of a rule-set name that are shown, the cut mark included.
pub const NAME_DISPLAY_MAX: usize = 40;

/// What ends a name that was cut to [`NAME_DISPLAY_MAX`].
const NAME_CUT_MARK: &str = "...";

/// `text` with every character that is not printable ASCII (`0x20` to `0x7E`) shown as `?`,
/// so that what is displayed stays ASCII and on one line.
pub fn printable_ascii(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c == ' ' || c.is_ascii_graphic() {
                c
            } else {
                '?'
            }
        })
        .collect()
}

/// A rule-set name as it is displayed: [`printable_ascii`], and at most
/// [`NAME_DISPLAY_MAX`] characters, a longer name ending in `...`.
///
/// For display only. The origin, the base of a save and the saved file keep the real name.
pub fn display_name(name: &str) -> String {
    let mut shown = printable_ascii(name);
    if shown.len() > NAME_DISPLAY_MAX {
        // One byte per character after `printable_ascii`.
        shown.truncate(NAME_DISPLAY_MAX - NAME_CUT_MARK.len());
        shown.push_str(NAME_CUT_MARK);
    }
    shown
}

/// Applies one action. This is the only way the controls change anything.
///
/// It does no IO itself: [`Action::Save`] is the only action that calls the host. A rule set
/// the core refuses leaves the simulation as it was and puts the core's message on the
/// status line.
pub fn apply_action(
    state: &mut SimState,
    controls: &mut Controls,
    host: &dyn Host,
    action: Action,
) {
    // While nothing is pinned, the rules in force are the random ones of the current seed,
    // which `R` may have changed since the last action.
    if state.rules.is_none() {
        controls.rule_seed = state.seed;
        controls.origin = Origin::Random {
            rule_seed: state.seed,
        };
    }

    if matches!(action, Action::Library(_)) && controls.library.is_empty() {
        controls.pending_discard = None;
        controls.status = "the library is empty".to_owned();
        return;
    }
    let discards = matches!(action, Action::Randomise | Action::Library(_));
    if discards && controls.has_unsaved_edits(state) && controls.pending_discard != Some(action) {
        controls.pending_discard = Some(action);
        controls.status = UNSAVED_STATUS.to_owned();
        return;
    }
    controls.pending_discard = None;

    match action {
        Action::MoveCursor { dx, dy } => {
            controls.cursor = match controls.cursor {
                Target::Weight { subject, other } => {
                    let last = state.sim.rules().colours().saturating_sub(1);
                    Target::Weight {
                        subject: stepped(subject, dy, last),
                        other: stepped(other, dx, last),
                    }
                }
                Target::Param(field) => {
                    let all = ParamField::ALL;
                    let index = all.iter().position(|each| *each == field).unwrap_or(0);
                    Target::Param(all[stepped(index, dy, all.len() - 1)])
                }
            };
        }
        Action::ToggleFocus => {
            std::mem::swap(&mut controls.cursor, &mut controls.parked);
        }
        Action::Nudge(direction, step) => {
            let target = controls.cursor;
            let what = describe(target);
            let candidate = match edit::nudge(state.sim.rules(), target, direction, step) {
                Ok(candidate) => candidate,
                Err(error) => {
                    controls.status = error.to_string();
                    return;
                }
            };
            let value = value_of(&candidate, target).unwrap_or(f32::NAN);
            if &candidate == state.sim.rules() {
                // At a limit: nothing to apply, so nothing becomes pinned or edited. A limit
                // the parameter rows do not show is named.
                controls.status = match edit::limit_reason(state.sim.rules(), target, direction) {
                    Some(reason) => format!("{what} stays at {value:?} ({reason})"),
                    None => format!("{what} stays at {value:?}"),
                };
                return;
            }
            match state.tweak_rules(candidate) {
                Ok(()) => {
                    controls.edited = true;
                    controls.status = format!("{what} = {value:?}");
                }
                Err(error) => controls.status = error.to_string(),
            }
        }
        Action::Randomise => {
            let rule_seed = controls.rule_seed.wrapping_add(1);
            let replaced = edit::randomised(state.sim.rules(), rule_seed)
                .and_then(|rules| state.replace_rules(rules));
            match replaced {
                Ok(()) => {
                    controls.rule_seed = rule_seed;
                    controls.origin = Origin::Random { rule_seed };
                    controls.edited = false;
                    controls.status = format!("random weights, rule seed {rule_seed}");
                }
                Err(error) => {
                    error!("random weights from rule seed {rule_seed} were refused: {error}");
                    controls.status = error.to_string();
                }
            }
        }
        Action::Library(delta) => {
            let len = controls.library.len() as i64;
            let index = match controls.library_index {
                Some(index) => (index as i64 + i64::from(delta)).rem_euclid(len),
                None if delta >= 0 => (i64::from(delta) - 1).rem_euclid(len),
                None => i64::from(delta).rem_euclid(len),
            } as usize;
            let entry = &controls.library[index];
            let name = entry.name.clone();
            match state.replace_rules(entry.rules.clone()) {
                Ok(()) => {
                    controls.library_index = Some(index);
                    controls.origin = Origin::Named { name: name.clone() };
                    controls.edited = false;
                    controls.clamp_cursor(state.sim.rules().colours());
                    let shown = display_name(&name);
                    controls.status = format!("library: {shown} ({} of {len})", index + 1);
                }
                Err(error) => {
                    error!("library entry {name} was refused: {error}");
                    controls.status = error.to_string();
                }
            }
        }
        Action::Save => {
            let rules = state.sim.rules();
            if let Some((saved, label)) = &controls.last_saved
                && saved == rules
            {
                controls.status = format!("already saved as {label}");
                return;
            }
            let base = save_base(&controls.origin);
            let description =
                save_description(&controls.origin, controls.edited, state.seed, rules);
            match host.save(&base, &description, rules) {
                Ok(label) => {
                    info!("saved {label}");
                    controls.status = format!("saved {label}");
                    controls.last_saved = Some((rules.clone(), label));
                }
                Err(error) => {
                    error!("save failed: {error}");
                    controls.status = format!("save failed: {error}");
                }
            }
        }
        Action::TogglePanel => controls.panel_visible = !controls.panel_visible,
    }
}

/// Reads the keys, maps them to actions and applies each.
///
/// First, any key that went down and is not the second press of a pending discard cancels
/// it ([`another_key_went_down`]). The run-control and camera keys are not actions and never
/// reach [`apply_action`], so this is where they end the unsaved-edits warning.
fn handle_keys(
    keys: Res<ButtonInput<KeyCode>>,
    host: Res<HostRes>,
    mut state: ResMut<SimState>,
    mut controls: ResMut<Controls>,
) {
    if let Some(guarded) = controls.pending_discard
        && another_key_went_down(&keys, guarded)
    {
        cancel_pending_discard(&mut controls);
    }
    for action in actions_from_keys(&keys) {
        apply_action(&mut state, &mut controls, &*host.0, action);
    }
}

/// Inserts [`Controls`] and handles the editing keys in `Update`, in [`SimWrites`], after
/// the run-control keys.
pub struct ControlsPlugin {
    /// The launch seed.
    pub seed: u64,
    /// The name of the `--rules` value, when there is one.
    pub named: Option<String>,
    pub library: Vec<LibraryEntry>,
    /// The first status line.
    pub status: String,
    /// Lines start-up could not log because no logger was running yet: one per library
    /// file that was skipped. Logged once with `warn!`.
    pub warnings: Vec<String>,
}

impl Plugin for ControlsPlugin {
    fn build(&self, app: &mut App) {
        let warnings = self.warnings.clone();
        app.insert_resource(Controls::new(
            self.seed,
            self.named.clone(),
            self.library.clone(),
            self.status.clone(),
        ))
        .add_systems(Startup, move || {
            for warning in &warnings {
                warn!("{warning}");
            }
        })
        .add_systems(Update, handle_keys.in_set(SimWrites).after(restart_on_key));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use gameofme_sim::{Adaptation, Conversion, ConversionSet, EnergySet, Params, Rng};

    use super::*;
    use crate::host::{MemoryHost, NativeHost};
    use crate::simulation::{SimConfig, SimPlugin, build_simulation, build_simulation_with_rules};

    use Direction::{Down, Up};
    use Step::{Coarse, Fine};

    const SEED: u64 = 7;

    fn small() -> SimConfig {
        SimConfig {
            particles: 50,
            ..SimConfig::default()
        }
    }

    /// Three colours, each drawn to the next.
    fn three_colours() -> RuleSet {
        RuleSet::new(
            3,
            vec![0.4, 0.7, -0.5, -0.5, 0.4, 0.7, 0.7, -0.5, 0.4],
            Params::default(),
        )
        .unwrap()
    }

    /// A six-colour entry whose weights are all `weight`.
    fn flat(weight: f32) -> RuleSet {
        RuleSet::new(6, vec![weight; 36], Params::default()).unwrap()
    }

    /// Four entries: three of six colours, then one of three.
    fn library() -> Vec<LibraryEntry> {
        let entry = |name: &str, rules| LibraryEntry {
            name: name.to_owned(),
            rules,
        };
        vec![
            entry("alpha", flat(0.1)),
            entry("beta", flat(0.2)),
            entry("gamma", flat(0.3)),
            entry("three", three_colours()),
        ]
    }

    /// A state as `SimPlugin` builds it: seed 7, 50 particles, the given rules or random ones.
    fn state_with(rules: Option<RuleSet>) -> SimState {
        let config = small();
        let sim = match &rules {
            Some(rules) => build_simulation_with_rules(&config, SEED, rules),
            None => build_simulation(&config, SEED),
        }
        .unwrap();
        SimState {
            sim,
            seed: SEED,
            config,
            rules,
            paused: false,
            generation: 0,
        }
    }

    /// Controls for [`state_with`]: named `start` when rules are given.
    fn controls_for(state: &SimState, library: Vec<LibraryEntry>) -> Controls {
        let named = state.rules.as_ref().map(|_| "start".to_owned());
        Controls::new(state.seed, named, library, "library: test".to_owned())
    }

    fn weight(subject: usize, other: usize) -> Target {
        Target::Weight { subject, other }
    }

    /// The invariant of the write contract: pinned rules are the rules in force.
    fn assert_pinned_rules_are_in_force(state: &SimState) {
        if let Some(pinned) = &state.rules {
            assert_eq!(pinned, state.sim.rules());
        }
    }

    // --- keys to actions ---

    fn keys_down(pressed: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut keys = ButtonInput::<KeyCode>::default();
        for &key in pressed {
            keys.press(key);
        }
        keys
    }

    #[test]
    fn each_key_maps_to_its_action() {
        let table = [
            (KeyCode::ArrowLeft, Action::MoveCursor { dx: -1, dy: 0 }),
            (KeyCode::ArrowRight, Action::MoveCursor { dx: 1, dy: 0 }),
            (KeyCode::ArrowUp, Action::MoveCursor { dx: 0, dy: -1 }),
            (KeyCode::ArrowDown, Action::MoveCursor { dx: 0, dy: 1 }),
            (KeyCode::Tab, Action::ToggleFocus),
            (KeyCode::Equal, Action::Nudge(Up, Coarse)),
            (KeyCode::Minus, Action::Nudge(Down, Coarse)),
            (KeyCode::KeyN, Action::Randomise),
            (KeyCode::BracketRight, Action::Library(1)),
            (KeyCode::BracketLeft, Action::Library(-1)),
            (KeyCode::KeyS, Action::Save),
            (KeyCode::KeyH, Action::TogglePanel),
        ];
        for (key, action) in table {
            assert_eq!(actions_from_keys(&keys_down(&[key])), [action], "{key:?}");
        }
    }

    #[test]
    fn shift_selects_the_fine_step_and_changes_no_other_key() {
        for shift in [KeyCode::ShiftLeft, KeyCode::ShiftRight] {
            assert_eq!(
                actions_from_keys(&keys_down(&[shift, KeyCode::Equal])),
                [Action::Nudge(Up, Fine)]
            );
            assert_eq!(
                actions_from_keys(&keys_down(&[shift, KeyCode::Minus])),
                [Action::Nudge(Down, Fine)]
            );
            assert_eq!(
                actions_from_keys(&keys_down(&[shift, KeyCode::KeyS])),
                [Action::Save]
            );
            assert_eq!(
                actions_from_keys(&keys_down(&[shift, KeyCode::KeyH])),
                [Action::TogglePanel]
            );
            assert!(actions_from_keys(&keys_down(&[shift])).is_empty());
        }
    }

    #[test]
    fn unrelated_keys_map_to_nothing() {
        for key in [
            KeyCode::KeyR,
            KeyCode::KeyF,
            KeyCode::Space,
            KeyCode::Period,
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::KeyA,
            KeyCode::Digit1,
            KeyCode::ControlLeft,
            KeyCode::SuperLeft,
            KeyCode::AltLeft,
        ] {
            assert!(actions_from_keys(&keys_down(&[key])).is_empty(), "{key:?}");
        }
        assert!(actions_from_keys(&ButtonInput::default()).is_empty());
    }

    #[test]
    fn h_toggles_the_panel_once_per_press_and_comes_last() {
        let mut keys = keys_down(&[KeyCode::KeyH]);
        assert_eq!(actions_from_keys(&keys), [Action::TogglePanel]);
        // Held into the next frame: no second toggle.
        keys.clear();
        assert!(keys.pressed(KeyCode::KeyH));
        assert!(actions_from_keys(&keys).is_empty());
        // With other keys in one frame it is applied after them.
        let keys = keys_down(&[KeyCode::KeyH, KeyCode::KeyS, KeyCode::Tab]);
        assert_eq!(
            actions_from_keys(&keys),
            [Action::ToggleFocus, Action::Save, Action::TogglePanel]
        );
    }

    #[test]
    fn h_through_the_keys_flips_the_flag_and_touches_nothing_else() {
        let mut app = headless(Box::new(MemoryHost::default()), None, library());
        let start = controls(&app).clone();
        let rules = state(&app).sim.rules().clone();
        tap(&mut app, &[KeyCode::KeyH]);
        assert!(!controls(&app).panel_visible);
        let mut hidden = start.clone();
        hidden.panel_visible = false;
        assert_eq!(controls(&app), &hidden);
        assert_eq!(state(&app).sim.rules(), &rules);
        assert_eq!(state(&app).rules, None);
        assert_eq!(state(&app).generation, 0);
        tap(&mut app, &[KeyCode::KeyH]);
        assert_eq!(controls(&app), &start);
    }

    #[test]
    fn a_held_key_gives_its_action_once() {
        let mut keys = keys_down(&[KeyCode::Equal]);
        assert_eq!(actions_from_keys(&keys), [Action::Nudge(Up, Coarse)]);
        // The next frame: still down, no longer just pressed.
        keys.clear();
        assert!(keys.pressed(KeyCode::Equal));
        assert!(actions_from_keys(&keys).is_empty());
    }

    #[test]
    fn several_keys_in_one_frame_come_in_a_fixed_order() {
        let keys = keys_down(&[KeyCode::KeyS, KeyCode::Equal, KeyCode::ArrowDown]);
        assert_eq!(
            actions_from_keys(&keys),
            [
                Action::MoveCursor { dx: 0, dy: 1 },
                Action::Nudge(Up, Coarse),
                Action::Save
            ]
        );
    }

    // --- cursor ---

    #[test]
    fn the_cursor_moves_inside_the_matrix_and_stops_at_the_edges() {
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        assert_eq!(controls.cursor, weight(0, 0));
        let mut go = |dx, dy| {
            apply_action(
                &mut state,
                &mut controls,
                &host,
                Action::MoveCursor { dx, dy },
            );
            controls.cursor
        };
        assert_eq!(go(-1, 0), weight(0, 0));
        assert_eq!(go(0, -1), weight(0, 0));
        assert_eq!(go(1, 0), weight(0, 1));
        assert_eq!(go(1, 0), weight(0, 2));
        assert_eq!(
            go(1, 0),
            weight(0, 2),
            "three colours: column 2 is the edge"
        );
        assert_eq!(go(0, 1), weight(1, 2));
        assert_eq!(go(0, 1), weight(2, 2));
        assert_eq!(go(0, 1), weight(2, 2));
        assert_eq!(go(-1, -1), weight(1, 1));
        assert_eq!(go(i32::MAX, i32::MIN), weight(0, 2));
        // Moving the cursor edits nothing and pins nothing.
        assert_eq!(state.sim.rules(), &three_colours());
        assert!(!controls.edited);
        assert_eq!(state.generation, 0);
    }

    #[test]
    fn tab_switches_to_the_parameters_and_back_to_the_same_cell() {
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        let mut act = |action| {
            apply_action(&mut state, &mut controls, &host, action);
            controls.cursor
        };
        act(Action::MoveCursor { dx: 2, dy: 1 });
        assert_eq!(act(Action::ToggleFocus), Target::Param(ParamField::RRepel));
        // Left and right do nothing among the parameters; up and down walk the six.
        assert_eq!(
            act(Action::MoveCursor { dx: 1, dy: 0 }),
            Target::Param(ParamField::RRepel)
        );
        assert_eq!(
            act(Action::MoveCursor { dx: 0, dy: -1 }),
            Target::Param(ParamField::RRepel)
        );
        let down = Action::MoveCursor { dx: 0, dy: 1 };
        for field in [
            ParamField::RPeak,
            ParamField::RAttract,
            ParamField::ForceStrength,
            ParamField::Friction,
            ParamField::MaxSpeed,
            ParamField::MaxSpeed,
        ] {
            assert_eq!(act(down), Target::Param(field));
        }
        assert_eq!(
            act(Action::MoveCursor { dx: 0, dy: -1 }),
            Target::Param(ParamField::Friction)
        );
        assert_eq!(act(Action::ToggleFocus), weight(1, 2));
        assert_eq!(
            act(Action::ToggleFocus),
            Target::Param(ParamField::Friction)
        );
    }

    // --- nudge ---

    #[test]
    fn a_nudge_changes_one_weight_keeps_the_particles_and_pins_the_rules() {
        let mut state = state_with(None);
        for _ in 0..5 {
            state.sim.step();
        }
        let before = state.sim.rules().clone();
        let particles = state.sim.particles().clone();
        let mut controls = controls_for(&state, Vec::new());
        controls.cursor = weight(2, 4);
        let host = MemoryHost::default();

        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));

        let expected = edit::nudge(&before, weight(2, 4), Up, Coarse).unwrap();
        assert_ne!(expected, before);
        assert_eq!(state.sim.rules(), &expected);
        assert_eq!(state.rules.as_ref(), Some(&expected));
        assert_eq!(state.sim.particles(), &particles);
        assert_eq!(state.sim.step_count(), 5);
        assert_eq!(state.generation, 0, "a nudge does not rebuild");
        assert!(controls.edited);
        assert_eq!(controls.origin, Origin::Random { rule_seed: SEED });
        let value = expected.matrix()[2 * 6 + 4];
        assert_eq!(
            controls.status,
            format!("force on colour 2 from colour 4 = {value:?}")
        );
        assert!(host.saved().is_empty(), "a nudge does not call the host");
    }

    #[test]
    fn a_nudge_on_a_parameter_changes_that_parameter_alone() {
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state, Vec::new());
        controls.cursor = Target::Param(ParamField::Friction);
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Down, Fine));
        let rules = state.sim.rules();
        assert_eq!(rules.matrix(), three_colours().matrix());
        assert_eq!(
            rules.params(),
            &Params {
                friction: 1.9,
                ..Params::default()
            }
        );
        assert_eq!(controls.status, "friction = 1.9");
        assert!(controls.edited);
        assert_pinned_rules_are_in_force(&state);
    }

    #[test]
    fn a_nudge_at_a_limit_changes_nothing_and_pins_nothing() {
        let mut state = state_with(None);
        let before = state.sim.rules().clone();
        let mut controls = controls_for(&state, Vec::new());
        // `r_repel` cannot go below 0; take it there, then once more.
        controls.cursor = Target::Param(ParamField::RRepel);
        let host = MemoryHost::default();
        for _ in 0..5 {
            apply_action(
                &mut state,
                &mut controls,
                &host,
                Action::Nudge(Down, Coarse),
            );
        }
        assert_eq!(state.sim.rules().params().r_repel, 0.0);
        let at_limit = state.sim.rules().clone();
        apply_action(
            &mut state,
            &mut controls,
            &host,
            Action::Nudge(Down, Coarse),
        );
        assert_eq!(state.sim.rules(), &at_limit);
        assert_eq!(controls.status, "r_repel stays at 0.0");

        assert_ne!(at_limit, before);

        // `r_peak` stops at `r_attract`.
        let mut state = state_with(None);
        let mut controls = controls_for(&state, Vec::new());
        controls.cursor = Target::Param(ParamField::RPeak);
        for _ in 0..8 {
            apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        }
        assert_eq!(state.sim.rules().params().r_peak, 75.0);
        assert_eq!(controls.status, "r_peak stays at 75.0");

        // From an unedited start a press at a limit edits nothing and pins nothing new.
        let mut state = state_with(Some(flat(1.0)));
        let mut controls = controls_for(&state, Vec::new());
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        assert_eq!(state.sim.rules(), &flat(1.0));
        assert!(!controls.edited);
        assert_eq!(
            controls.status,
            "force on colour 0 from colour 0 stays at 1.0"
        );
    }

    #[test]
    fn a_refused_nudge_shows_the_core_s_message_and_changes_nothing() {
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state, Vec::new());
        // A cursor outside the matrix cannot be reached with the keys; put it there by hand.
        controls.cursor = weight(5, 5);
        let particles = state.sim.particles().clone();
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        assert_eq!(
            controls.status,
            gameofme_sim::SimError::ColourOutOfRange.to_string()
        );
        assert_eq!(state.sim.rules(), &three_colours());
        assert_eq!(state.sim.particles(), &particles);
        assert!(!controls.edited);
        assert_eq!(controls.cursor, weight(5, 5));
    }

    // --- randomise ---

    #[test]
    fn randomise_draws_the_next_rule_seed_and_restarts_at_this_seed() {
        let mut state = state_with(None);
        for _ in 0..5 {
            state.sim.step();
        }
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();

        apply_action(&mut state, &mut controls, &host, Action::Randomise);

        // Six colours and default parameters: `random 8` is the matrix seed 8 draws.
        let eight = build_simulation(&small(), 8).unwrap();
        assert_eq!(state.sim.rules(), eight.rules());
        assert_eq!(state.rules.as_ref(), Some(eight.rules()));
        assert_eq!(state.seed, SEED);
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.generation, 1);
        let fresh = build_simulation_with_rules(&small(), SEED, eight.rules()).unwrap();
        assert_eq!(state.sim.particles(), fresh.particles());
        assert_eq!(controls.origin, Origin::Random { rule_seed: 8 });
        assert_eq!(controls.rule_seed, 8);
        assert!(!controls.edited);
        assert_eq!(controls.status, "random weights, rule seed 8");

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        let nine = RuleSet::random(6, Params::default(), &mut Rng::new(9)).unwrap();
        assert_eq!(state.sim.rules(), &nine);
        assert_eq!(controls.origin, Origin::Random { rule_seed: 9 });
        assert_eq!(state.generation, 2);
    }

    #[test]
    fn randomise_keeps_the_colour_count_and_the_parameters() {
        let odd = Params {
            friction: 0.15,
            force_strength: 66.0,
            ..Params::default()
        };
        let start = RuleSet::new(3, vec![0.0; 9], odd).unwrap();
        let mut state = state_with(Some(start));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        let expected = RuleSet::random(3, odd, &mut Rng::new(8)).unwrap();
        assert_eq!(state.sim.rules(), &expected);
        assert_eq!(controls.origin, Origin::Random { rule_seed: 8 });
        assert_pinned_rules_are_in_force(&state);
    }

    #[test]
    fn the_rule_seed_follows_the_app_seed_while_nothing_is_pinned() {
        // `R` moved the seed to 9 and drew seed 9's weights. The next random weights are
        // then seed 10's: seed 8's would be older than what is on screen.
        let mut state = state_with(None);
        let mut controls = controls_for(&state, Vec::new());
        assert_eq!(controls.origin, Origin::Random { rule_seed: SEED });
        state.restart(9).unwrap();
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Save);
        assert_eq!(host.saved()[0].0, "random-9-001.toml");
        assert_eq!(controls.origin, Origin::Random { rule_seed: 9 });
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.origin, Origin::Random { rule_seed: 10 });

        // Once pinned, `R` no longer moves the rule seed.
        state.restart(20).unwrap();
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.origin, Origin::Random { rule_seed: 11 });
        assert_eq!(state.seed, 20);
    }

    // --- library ---

    #[test]
    fn the_library_is_walked_in_order_and_wraps_round() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        assert_eq!(controls.library_index, None);
        for (index, name) in ["alpha", "beta", "gamma"].into_iter().enumerate() {
            apply_action(&mut state, &mut controls, &host, Action::Library(1));
            assert_eq!(controls.library_index, Some(index));
            assert_eq!(state.sim.rules(), &library()[index].rules);
            assert_eq!(
                controls.origin,
                Origin::Named {
                    name: name.to_owned()
                }
            );
            assert_eq!(
                controls.status,
                format!("library: {name} ({} of 4)", index + 1)
            );
            assert_eq!(state.generation, index as u64 + 1);
            assert_eq!(state.sim.step_count(), 0);
            assert_eq!(state.seed, SEED);
            assert!(!controls.edited);
            assert_pinned_rules_are_in_force(&state);
        }
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.library_index, Some(3));
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.library_index, Some(0), "next from the last wraps");
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(
            controls.library_index,
            Some(3),
            "previous from the first wraps"
        );
        assert_eq!(state.sim.rules(), &three_colours());
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(controls.library_index, Some(2));
    }

    #[test]
    fn previous_from_no_entry_goes_to_the_last() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(controls.library_index, Some(3));
        assert_eq!(state.sim.rules(), &three_colours());
    }

    #[test]
    fn a_library_entry_restarts_with_its_own_colour_count() {
        let mut state = state_with(None);
        for _ in 0..5 {
            state.sim.step();
        }
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        let fresh = build_simulation_with_rules(&small(), SEED, &three_colours()).unwrap();
        assert_eq!(state.sim.particles(), fresh.particles());
        assert!(state.sim.particles().colours().iter().all(|c| *c < 3));
        assert_eq!(state.sim.step_count(), 0);
    }

    #[test]
    fn a_smaller_colour_count_brings_the_cursor_back_into_the_matrix() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        controls.cursor = weight(5, 1);
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(controls.cursor, weight(2, 1));

        // The parked matrix place is brought in too, so Tab cannot take the cursor outside.
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        controls.cursor = weight(4, 5);
        apply_action(&mut state, &mut controls, &host, Action::ToggleFocus);
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.library_index, Some(3));
        assert_eq!(controls.cursor, Target::Param(ParamField::RRepel));
        apply_action(&mut state, &mut controls, &host, Action::ToggleFocus);
        assert_eq!(controls.cursor, weight(2, 2));
        // And a nudge there works.
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        assert_eq!(state.sim.rules().matrix()[8], 0.5);
    }

    #[test]
    fn an_empty_library_sets_the_status_and_changes_nothing() {
        let mut state = state_with(None);
        let before = state.sim.rules().clone();
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        for delta in [1, -1] {
            controls.status.clear();
            apply_action(&mut state, &mut controls, &host, Action::Library(delta));
            assert_eq!(controls.status, "the library is empty");
            assert_eq!(controls.library_index, None);
            assert_eq!(state.sim.rules(), &before);
            assert_eq!(state.rules, None);
            assert_eq!(state.generation, 0);
        }
        // Even with unsaved edits there is nothing to guard.
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.status, "the library is empty");
        assert_eq!(controls.pending_discard, None);
    }

    // --- the unsaved edits guard ---

    #[test]
    fn the_first_discarding_press_only_warns_and_the_second_goes_through() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        let edited = state.sim.rules().clone();

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(
            state.sim.rules(),
            &edited,
            "the first press changes no rule"
        );
        assert_eq!(controls.status, UNSAVED_STATUS);
        assert_eq!(
            controls.status,
            "unsaved edits: S saves, the same key again discards"
        );
        assert_eq!(controls.pending_discard, Some(Action::Randomise));
        assert_eq!(state.generation, 0);
        assert!(controls.edited);

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        let eight = RuleSet::random(6, Params::default(), &mut Rng::new(8)).unwrap();
        assert_eq!(state.sim.rules(), &eight);
        assert_eq!(controls.pending_discard, None);
        assert!(!controls.edited);

        // Unedited again: the next discarding press goes straight through.
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.library_index, Some(0));
    }

    #[test]
    fn any_other_action_cancels_the_pending_discard() {
        let others = [
            Action::MoveCursor { dx: 1, dy: 0 },
            Action::ToggleFocus,
            Action::Nudge(Down, Fine),
            Action::Save,
            Action::TogglePanel,
        ];
        for other in others {
            let mut state = state_with(None);
            let mut controls = controls_for(&state, library());
            let host = MemoryHost {
                fail_saves: true,
                ..MemoryHost::default()
            };
            apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
            apply_action(&mut state, &mut controls, &host, Action::Randomise);
            assert_eq!(controls.pending_discard, Some(Action::Randomise));
            apply_action(&mut state, &mut controls, &host, other);
            assert_eq!(controls.pending_discard, None, "{other:?}");
            let edited = state.sim.rules().clone();
            apply_action(&mut state, &mut controls, &host, Action::Randomise);
            assert_eq!(state.sim.rules(), &edited, "{other:?}: N must warn again");
            assert_eq!(controls.status, UNSAVED_STATUS);
            assert_eq!(state.generation, 0);
        }
    }

    #[test]
    fn a_different_discarding_action_is_not_the_same_key_again() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        let edited = state.sim.rules().clone();
        for action in [
            Action::Randomise,
            Action::Library(1),
            Action::Library(-1),
            Action::Randomise,
        ] {
            apply_action(&mut state, &mut controls, &host, action);
            assert_eq!(state.sim.rules(), &edited, "{action:?}");
            assert_eq!(controls.pending_discard, Some(action));
            assert_eq!(controls.status, UNSAVED_STATUS);
        }
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_ne!(state.sim.rules(), &edited);
    }

    #[test]
    fn saved_edits_are_not_guarded_until_the_next_edit() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Save);
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.library_index, Some(0), "saved: nothing to lose");

        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.library_index, Some(0));
        assert_eq!(controls.status, UNSAVED_STATUS);
    }

    // --- save ---

    #[test]
    fn save_hands_the_rules_in_force_to_the_host_once() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        let particles = state.sim.particles().clone();

        apply_action(&mut state, &mut controls, &host, Action::Save);
        let saved = host.saved();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].0, "random-7-001.toml");
        let file = gameofme_rules::parse(&saved[0].1).unwrap();
        assert_eq!(&file.rules, state.sim.rules());
        assert_eq!(file.name, "random-7-001");
        assert_eq!(
            file.description,
            "Saved from the gameofme app. Started from random weights (rule seed 7), then \
             edited by hand. App seed 7."
        );
        assert_eq!(controls.status, "saved memory:random-7-001.toml");
        assert_eq!(
            controls.last_saved,
            Some((
                state.sim.rules().clone(),
                "memory:random-7-001.toml".to_owned()
            ))
        );
        // Saving changes nothing in the simulation.
        assert_eq!(state.sim.particles(), &particles);
        assert_eq!(state.generation, 0);

        apply_action(&mut state, &mut controls, &host, Action::Save);
        assert_eq!(host.saved().len(), 1, "a second S adds nothing");
        assert_eq!(controls.status, "already saved as memory:random-7-001.toml");

        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let saved = host.saved();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[1].0, "random-7-002.toml");
        assert_eq!(
            &gameofme_rules::parse(&saved[1].1).unwrap().rules,
            state.sim.rules()
        );
        assert_ne!(saved[0].1, saved[1].1);
        assert_eq!(controls.status, "saved memory:random-7-002.toml");
    }

    #[test]
    fn save_names_the_file_after_a_library_entry() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let saved = host.saved();
        assert_eq!(saved[0].0, "alpha-001.toml");
        let file = gameofme_rules::parse(&saved[0].1).unwrap();
        assert_eq!(file.rules, flat(0.1));
        assert_eq!(
            file.description,
            "Saved from the gameofme app. Started from alpha. App seed 7."
        );
    }

    #[test]
    fn save_base_is_made_from_the_origin() {
        let named = |name: &str| {
            save_base(&Origin::Named {
                name: name.to_owned(),
            })
        };
        assert_eq!(named("herds"), "herds");
        assert_eq!(named("hot-gas"), "hot-gas");
        assert_eq!(named("random-7-001"), "random-7-001");
        assert_eq!(named("My Rules_v2.final"), "my-rules-v2-final");
        assert_eq!(named(""), "rules");
        assert_eq!(named("caf\u{e9} \u{1F600}/..\\x"), "caf-------x");
        assert_eq!(save_base(&Origin::Random { rule_seed: 7 }), "random-7");
        assert_eq!(
            save_base(&Origin::Random {
                rule_seed: u64::MAX
            }),
            "random-18446744073709551615"
        );
        // Whatever the name, the base is one the rule file functions accept.
        let rules = three_colours();
        for name in ["", "-", "A", "a/b", "a.b", "\n", "\u{0}\"'"] {
            let base = named(name);
            gameofme_rules::render_numbered(&base, 1, "", &rules)
                .unwrap_or_else(|error| panic!("{name:?} gave {base:?}: {error}"));
        }
    }

    #[test]
    fn a_save_from_an_oddly_named_origin_still_parses() {
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state, Vec::new());
        controls.origin = Origin::Named {
            name: "odd \"name\"\n\\ caf\u{e9}".to_owned(),
        };
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let saved = host.saved();
        assert_eq!(saved.len(), 1, "{}", controls.status);
        assert_eq!(saved[0].0, "odd--name----caf--001.toml");
        let file = gameofme_rules::parse(&saved[0].1).unwrap();
        assert_eq!(file.rules, three_colours());
        assert!(file.description.contains("odd \"name\"\n\\ caf\u{e9}"));
    }

    #[test]
    fn a_failing_host_leaves_everything_as_it_was() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, Vec::new());
        let good = MemoryHost::default();
        apply_action(&mut state, &mut controls, &good, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &good, Action::Save);
        let last_saved = controls.last_saved.clone();
        assert!(last_saved.is_some());

        let failing = MemoryHost {
            fail_saves: true,
            ..MemoryHost::default()
        };
        apply_action(
            &mut state,
            &mut controls,
            &failing,
            Action::Nudge(Up, Coarse),
        );
        let rules = state.sim.rules().clone();
        apply_action(&mut state, &mut controls, &failing, Action::Save);
        assert_eq!(controls.status, "save failed: this host cannot save");
        assert!(controls.status.starts_with("save failed:"));
        assert_eq!(controls.last_saved, last_saved);
        assert!(failing.saved().is_empty());
        assert_eq!(state.sim.rules(), &rules);
        assert!(controls.edited);
        // The simulation carries on.
        state.sim.step();
        assert_eq!(state.sim.step_count(), 1);
        // And the edits are still guarded.
        apply_action(&mut state, &mut controls, &failing, Action::Randomise);
        assert_eq!(controls.status, UNSAVED_STATUS);
    }

    #[test]
    fn toggle_panel_flips_the_flag_and_nothing_else() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        let before = controls.clone();
        assert!(controls.panel_visible);
        apply_action(&mut state, &mut controls, &host, Action::TogglePanel);
        assert!(!controls.panel_visible);
        apply_action(&mut state, &mut controls, &host, Action::TogglePanel);
        assert_eq!(controls, before);
        assert_eq!(state.rules, None);
    }

    // --- through the app, with key presses ---

    fn headless(host: Box<dyn Host>, rules: Option<RuleSet>, library: Vec<LibraryEntry>) -> App {
        headless_in(small(), host, rules, library)
    }

    /// [`headless`] with a config of the test's choosing.
    fn headless_in(
        config: SimConfig,
        host: Box<dyn Host>,
        rules: Option<RuleSet>,
        library: Vec<LibraryEntry>,
    ) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            // Time stands still unless a test says otherwise, so nothing steps by itself.
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
            .insert_resource(HostRes(host))
            .add_plugins((
                SimPlugin {
                    config,
                    seed: SEED,
                    rules: rules.clone(),
                },
                ControlsPlugin {
                    seed: SEED,
                    named: rules.map(|_| "start".to_owned()),
                    library,
                    status: "library: test".to_owned(),
                    warnings: vec!["skipped.toml: a test warning".to_owned()],
                },
            ));
        app.update();
        app
    }

    /// Presses the keys for one frame, the way Bevy's input system would report a tap.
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

    #[test]
    fn the_plugin_starts_with_the_launch_state() {
        let app = headless(Box::new(MemoryHost::default()), None, library());
        let start = controls(&app);
        assert_eq!(
            start,
            &Controls::new(SEED, None, library(), "library: test".to_owned())
        );
        assert_eq!(start.origin, Origin::Random { rule_seed: SEED });
        assert_eq!(start.cursor, weight(0, 0));
        assert!(start.panel_visible);

        let app = headless(
            Box::new(MemoryHost::default()),
            Some(three_colours()),
            Vec::new(),
        );
        assert_eq!(
            controls(&app).origin,
            Origin::Named {
                name: "start".to_owned()
            }
        );
    }

    #[test]
    fn a_nudge_through_the_keys_changes_exactly_one_weight() {
        // A fixed weight under the cursor, so the expected values are worked out by hand
        // from design 1.5 and do not depend on what a seed draws. 0.4996 is 499.6
        // thousandths, which rounds to 500 before the step is taken; the next multiple of
        // 100 strictly above 500 is 600. (Stepping from the unrounded value would give 0.5.)
        let mut matrix = vec![0.25; 36];
        let index = 6 + 2;
        matrix[index] = 0.4996;
        let start = RuleSet::new(6, matrix, Params::default()).unwrap();
        let mut app = headless(Box::new(MemoryHost::default()), Some(start), Vec::new());
        let before = state(&app).sim.rules().clone();
        let particles = state(&app).sim.particles().clone();

        // To row 1, column 2, then one coarse step up.
        tap(&mut app, &[KeyCode::ArrowDown]);
        tap(&mut app, &[KeyCode::ArrowRight]);
        tap(&mut app, &[KeyCode::ArrowRight]);
        assert_eq!(controls(&app).cursor, weight(1, 2));
        assert_eq!(state(&app).sim.rules(), &before, "arrows edit nothing");
        tap(&mut app, &[KeyCode::Equal]);

        let after = state(&app).sim.rules().clone();
        assert_eq!(after.matrix()[index], 0.6);
        for other in (0..36).filter(|other| *other != index) {
            assert_eq!(
                after.matrix()[other].to_bits(),
                before.matrix()[other].to_bits()
            );
        }
        assert_eq!(after.params(), before.params());
        assert_eq!(after.colours(), 6);
        assert_eq!(state(&app).sim.particles(), &particles);
        assert_eq!(state(&app).rules.as_ref(), Some(&after));

        // Shift takes the fine step back down.
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Minus]);
        // 600 thousandths; the next multiple of 10 strictly below is 590.
        let fine = state(&app).sim.rules().matrix()[index];
        assert_eq!(fine, 0.59);

        // Holding the key changes the value once.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Equal);
        for _ in 0..4 {
            app.update();
            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .clear();
        }
        assert_eq!(
            state(&app).sim.rules().matrix()[index],
            0.6,
            "one coarse step up from the fine value lands on the next tenth"
        );
    }

    #[test]
    fn after_a_nudge_r_keeps_the_rules() {
        let mut app = headless(Box::new(MemoryHost::default()), None, Vec::new());
        tap(&mut app, &[KeyCode::Equal]);
        let edited = state(&app).sim.rules().clone();
        assert_ne!(&edited, build_simulation(&small(), SEED).unwrap().rules());

        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 8);
        assert_eq!(state(&app).sim.rules(), &edited);
        let fresh = build_simulation_with_rules(&small(), 8, &edited).unwrap();
        assert_eq!(state(&app).sim.particles(), fresh.particles());
        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 9);
        assert_eq!(state(&app).sim.rules(), &edited);
    }

    #[test]
    fn without_an_edit_r_draws_the_rules_of_the_next_seed_as_before() {
        let mut app = headless(Box::new(MemoryHost::default()), None, library());
        // Moving the cursor, Tab and a save pin nothing.
        tap(&mut app, &[KeyCode::ArrowRight]);
        tap(&mut app, &[KeyCode::Tab]);
        tap(&mut app, &[KeyCode::KeyS]);
        tap(&mut app, &[KeyCode::KeyR]);
        let fresh = build_simulation(&small(), 8).unwrap();
        assert_eq!(state(&app).seed, 8);
        assert_eq!(state(&app).rules, None);
        assert_eq!(state(&app).sim.rules(), fresh.rules());
        assert_eq!(state(&app).sim.particles(), fresh.particles());
    }

    #[test]
    fn the_bracket_keys_walk_the_library() {
        let mut app = headless(Box::new(MemoryHost::default()), None, library());
        for index in 0..3 {
            tap(&mut app, &[KeyCode::BracketRight]);
            assert_eq!(controls(&app).library_index, Some(index));
            assert_eq!(state(&app).sim.rules(), &library()[index].rules);
        }
        tap(&mut app, &[KeyCode::BracketLeft]);
        tap(&mut app, &[KeyCode::BracketLeft]);
        assert_eq!(controls(&app).library_index, Some(0));
        tap(&mut app, &[KeyCode::BracketLeft]);
        assert_eq!(controls(&app).library_index, Some(3), "wraps to the last");
        assert_eq!(state(&app).sim.rules().colours(), 3);
        assert_eq!(state(&app).seed, SEED);
    }

    #[test]
    fn the_guard_through_the_keys() {
        let mut app = headless(Box::new(MemoryHost::default()), None, Vec::new());
        tap(&mut app, &[KeyCode::Equal]);
        let edited = state(&app).sim.rules().clone();

        tap(&mut app, &[KeyCode::KeyN]);
        assert_eq!(state(&app).sim.rules(), &edited);
        assert_eq!(controls(&app).status, UNSAVED_STATUS);
        // An arrow in between: the next N warns again and does not randomise.
        tap(&mut app, &[KeyCode::ArrowRight]);
        tap(&mut app, &[KeyCode::KeyN]);
        assert_eq!(state(&app).sim.rules(), &edited);
        assert_eq!(controls(&app).status, UNSAVED_STATUS);
        // N straight after N randomises.
        tap(&mut app, &[KeyCode::KeyN]);
        let eight = RuleSet::random(6, Params::default(), &mut Rng::new(8)).unwrap();
        assert_eq!(state(&app).sim.rules(), &eight);
        assert_eq!(state(&app).sim.step_count(), 0);
    }

    #[test]
    fn r_and_n_in_one_frame_restart_first_and_then_randomise() {
        // The run-control keys are handled before the editing keys.
        let mut app = headless(Box::new(MemoryHost::default()), None, Vec::new());
        tap(&mut app, &[KeyCode::KeyR, KeyCode::KeyN]);
        assert_eq!(state(&app).seed, 8);
        let nine = RuleSet::random(6, Params::default(), &mut Rng::new(9)).unwrap();
        assert_eq!(state(&app).sim.rules(), &nine);
        assert_eq!(controls(&app).origin, Origin::Random { rule_seed: 9 });
        assert_eq!(state(&app).generation, 2);
    }

    #[test]
    fn s_saves_through_the_host_in_the_resource() {
        let host = MemoryHost::default();
        let mut app = headless(Box::new(host.clone()), None, Vec::new());
        tap(&mut app, &[KeyCode::Equal]);
        tap(&mut app, &[KeyCode::KeyS]);
        let saved = host.saved();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            &gameofme_rules::parse(&saved[0].1).unwrap().rules,
            state(&app).sim.rules()
        );
        assert_eq!(controls(&app).status, "saved memory:random-7-001.toml");
        tap(&mut app, &[KeyCode::KeyS]);
        assert_eq!(host.saved().len(), 1);
        assert_eq!(
            controls(&app).status,
            "already saved as memory:random-7-001.toml"
        );
    }

    #[test]
    fn a_failed_save_through_the_keys_leaves_the_simulation_stepping() {
        let host = MemoryHost {
            fail_saves: true,
            ..MemoryHost::default()
        };
        let mut app = headless(Box::new(host.clone()), None, Vec::new());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        tap(&mut app, &[KeyCode::KeyS]);
        assert!(controls(&app).status.starts_with("save failed:"));
        assert_eq!(controls(&app).last_saved, None);
        assert!(host.saved().is_empty());
        let before = state(&app).sim.step_count();
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(state(&app).sim.step_count(), before + 5);
    }

    #[test]
    fn idle_frames_change_nothing() {
        let host = MemoryHost::default();
        let mut app = headless(Box::new(host.clone()), None, library());
        let start = controls(&app).clone();
        let rules = state(&app).sim.rules().clone();
        for _ in 0..20 {
            app.update();
        }
        assert_eq!(controls(&app), &start);
        assert_eq!(state(&app).sim.rules(), &rules);
        assert_eq!(state(&app).rules, None);
        assert_eq!(state(&app).generation, 0);
        assert!(host.saved().is_empty());
    }

    // --- the guard and the keys that are not actions ---

    /// An app with one coarse nudge made and the library of four entries.
    fn edited_app() -> (App, RuleSet) {
        let mut app = headless(Box::new(MemoryHost::default()), None, library());
        tap(&mut app, &[KeyCode::Equal]);
        let edited = state(&app).sim.rules().clone();
        (app, edited)
    }

    #[test]
    fn r_between_two_presses_of_n_cancels_the_discard() {
        let (mut app, edited) = edited_app();
        tap(&mut app, &[KeyCode::KeyN]);
        assert_eq!(controls(&app).pending_discard, Some(Action::Randomise));
        assert_eq!(controls(&app).status, UNSAVED_STATUS);

        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 8, "R still restarts");
        assert_eq!(controls(&app).pending_discard, None);
        assert_eq!(controls(&app).status, "", "the warning no longer applies");

        tap(&mut app, &[KeyCode::KeyN]);
        assert_eq!(state(&app).sim.rules(), &edited, "N must warn again");
        assert_eq!(controls(&app).status, UNSAVED_STATUS);
        assert_eq!(controls(&app).pending_discard, Some(Action::Randomise));
        assert!(controls(&app).edited);
        assert_eq!(controls(&app).origin, Origin::Random { rule_seed: SEED });
    }

    #[test]
    fn space_and_full_stop_and_any_wait_cancel_a_pending_library_switch() {
        let (mut app, edited) = edited_app();
        tap(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(controls(&app).pending_discard, Some(Action::Library(1)));

        tap(&mut app, &[KeyCode::Space]);
        assert!(state(&app).paused, "Space still pauses");
        assert_eq!(controls(&app).pending_discard, None);
        assert_eq!(controls(&app).status, "");
        tap(&mut app, &[KeyCode::Period]);
        for _ in 0..600 {
            app.update();
        }

        tap(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(state(&app).sim.rules(), &edited, "] must warn again");
        assert_eq!(controls(&app).library_index, None);
        assert_eq!(controls(&app).status, UNSAVED_STATUS);
        assert!(controls(&app).edited);
    }

    #[test]
    fn every_key_but_the_repeat_and_the_modifiers_cancels_a_pending_discard() {
        // Run control, the camera, keys bound to nothing, and the other discarding keys.
        let others = [
            KeyCode::KeyR,
            KeyCode::Space,
            KeyCode::Period,
            KeyCode::KeyF,
            KeyCode::KeyQ,
            KeyCode::Escape,
            KeyCode::F5,
            KeyCode::Digit1,
            KeyCode::CapsLock,
        ];
        for other in others {
            let (mut app, _) = edited_app();
            tap(&mut app, &[KeyCode::KeyN]);
            tap(&mut app, &[other]);
            assert_eq!(controls(&app).pending_discard, None, "{other:?}");
            assert_eq!(controls(&app).status, "", "{other:?}");
            // The edits are still there and still guarded.
            let rules = state(&app).sim.rules().clone();
            tap(&mut app, &[KeyCode::KeyN]);
            assert_eq!(state(&app).sim.rules(), &rules, "{other:?}");
            assert_eq!(controls(&app).status, UNSAVED_STATUS, "{other:?}");
        }
    }

    #[test]
    fn a_modifier_alone_does_not_cancel_a_pending_discard() {
        for modifier in MODIFIER_KEYS {
            let (mut app, edited) = edited_app();
            tap(&mut app, &[KeyCode::KeyN]);
            let warned = controls(&app).clone();

            tap(&mut app, &[modifier]);
            assert_eq!(controls(&app), &warned, "{modifier:?}");

            tap(&mut app, &[KeyCode::KeyN]);
            assert_ne!(state(&app).sim.rules(), &edited, "{modifier:?}");
            assert_eq!(controls(&app).origin, Origin::Random { rule_seed: 8 });
            assert!(!controls(&app).edited);
        }
    }

    #[test]
    fn the_second_press_may_come_with_a_modifier_held() {
        let (mut app, edited) = edited_app();
        tap(&mut app, &[KeyCode::KeyN]);
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyN]);
        assert_ne!(state(&app).sim.rules(), &edited);
        assert_eq!(controls(&app).origin, Origin::Random { rule_seed: 8 });
    }

    #[test]
    fn idle_frames_alone_do_not_cancel_a_pending_discard() {
        let (mut app, edited) = edited_app();
        tap(&mut app, &[KeyCode::KeyN]);
        let warned = controls(&app).clone();
        for _ in 0..600 {
            app.update();
        }
        assert_eq!(controls(&app), &warned);
        assert_eq!(controls(&app).status, UNSAVED_STATUS);

        // A key that is merely held from before is not a new press either.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyQ);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        assert_eq!(
            controls(&app).pending_discard,
            None,
            "the press itself cancels"
        );
        tap(&mut app, &[KeyCode::KeyN]);
        let warned = controls(&app).clone();
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(controls(&app), &warned, "Q held down is not pressed again");

        tap(&mut app, &[KeyCode::KeyN]);
        assert_ne!(state(&app).sim.rules(), &edited);
    }

    #[test]
    fn a_key_with_the_repeat_in_one_frame_cancels_first_so_the_repeat_warns_again() {
        let (mut app, edited) = edited_app();
        tap(&mut app, &[KeyCode::KeyN]);
        tap(&mut app, &[KeyCode::KeyR, KeyCode::KeyN]);
        assert_eq!(state(&app).sim.rules(), &edited);
        assert_eq!(controls(&app).pending_discard, Some(Action::Randomise));
        assert_eq!(controls(&app).status, UNSAVED_STATUS);
    }

    #[test]
    fn a_cancelled_discard_leaves_a_newer_status_alone() {
        let mut state = state_with(None);
        let mut controls = controls_for(&state, library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        controls.status = "something newer".to_owned();
        cancel_pending_discard(&mut controls);
        assert_eq!(controls.pending_discard, None);
        assert_eq!(controls.status, "something newer");
    }

    #[test]
    fn another_key_went_down_tells_the_repeat_and_the_modifiers_from_the_rest() {
        let n = Action::Randomise;
        assert!(!another_key_went_down(&keys_down(&[]), n));
        assert!(!another_key_went_down(&keys_down(&[KeyCode::KeyN]), n));
        assert!(!another_key_went_down(&keys_down(&MODIFIER_KEYS), n));
        assert!(!another_key_went_down(
            &keys_down(&[KeyCode::ShiftRight, KeyCode::KeyN]),
            n
        ));
        for other in [KeyCode::KeyR, KeyCode::BracketRight, KeyCode::F12] {
            assert!(another_key_went_down(&keys_down(&[other]), n), "{other:?}");
            assert!(another_key_went_down(
                &keys_down(&[KeyCode::KeyN, other]),
                n
            ));
        }
        // The two bracket keys are different actions.
        let next = Action::Library(1);
        assert!(!another_key_went_down(
            &keys_down(&[KeyCode::BracketRight]),
            next
        ));
        assert!(another_key_went_down(
            &keys_down(&[KeyCode::BracketLeft]),
            next
        ));
        assert!(another_key_went_down(&keys_down(&[KeyCode::KeyN]), next));
    }

    // --- names as they are displayed ---

    #[test]
    fn printable_ascii_replaces_everything_else_with_a_question_mark() {
        assert_eq!(printable_ascii("herds-001 v2 ~x~"), "herds-001 v2 ~x~");
        assert_eq!(printable_ascii("caf\u{e9}"), "caf?");
        assert_eq!(printable_ascii("\u{89c4}\u{5219}"), "??");
        assert_eq!(printable_ascii("two\nlines"), "two?lines");
        assert_eq!(printable_ascii("tab\there"), "tab?here");
        assert_eq!(printable_ascii("a\r\0\u{7f}\u{1b}b"), "a????b");
        assert_eq!(printable_ascii(""), "");
        // Every printable ASCII character is kept, one output character per input one.
        let all: String = (0x20_u8..=0x7e).map(char::from).collect();
        assert_eq!(printable_ascii(&all), all);
        let mixed = "x\u{1f600}y\u{a0}z";
        assert_eq!(printable_ascii(mixed), "x?y?z");
    }

    #[test]
    fn display_name_cuts_a_long_name_and_marks_the_cut() {
        assert_eq!(NAME_DISPLAY_MAX, 40);
        let exactly = "a".repeat(40);
        assert_eq!(display_name(&exactly), exactly, "40 fit");
        let longer = format!("{}b", "a".repeat(40));
        let shown = display_name(&longer);
        assert_eq!(shown, format!("{}...", "a".repeat(37)));
        assert_eq!(shown.len(), 40);
        assert_eq!(display_name(&"z".repeat(250)).len(), 40);
        // Counted in characters, not bytes: 40 two-byte characters are not cut.
        assert_eq!(display_name(&"\u{e9}".repeat(40)), "?".repeat(40));
        assert_eq!(
            display_name(&"\u{89c4}".repeat(41)),
            format!("{}...", "?".repeat(37))
        );
        assert_eq!(display_name("caf\u{e9}"), "caf?");
        assert_eq!(display_name("two\nlines"), "two?lines");
        assert_eq!(display_name("flocks"), "flocks");
    }

    #[test]
    fn the_library_status_shows_the_display_name_and_the_origin_keeps_the_real_one() {
        let long = "n".repeat(60);
        for (name, shown) in [
            ("caf\u{e9}\tau\nlait", "caf??au?lait".to_owned()),
            (long.as_str(), format!("{}...", "n".repeat(37))),
        ] {
            let mut state = state_with(None);
            let entries = vec![LibraryEntry {
                name: name.to_owned(),
                rules: flat(0.1),
            }];
            let mut controls = controls_for(&state, entries);
            let host = MemoryHost::default();
            apply_action(&mut state, &mut controls, &host, Action::Library(1));
            assert_eq!(controls.status, format!("library: {shown} (1 of 1)"));
            assert_eq!(
                controls.origin,
                Origin::Named {
                    name: name.to_owned()
                }
            );
            assert_eq!(
                save_base(&controls.origin).chars().count(),
                name.chars().count()
            );
        }
    }

    // --- the native host: these two tests create files, in a temporary directory ---

    /// A directory for one test, removed when the guard is dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let dir = std::env::temp_dir()
                .join(format!("gameofme-controls-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn native(save_dir: PathBuf) -> NativeHost {
        NativeHost {
            // Never listed: the controls only save.
            library_dir: PathBuf::from("no-such-library"),
            save_dir,
        }
    }

    #[test]
    fn s_with_the_native_host_writes_a_file_that_loads_back_and_is_scored_by_the_runner() {
        let scratch = Scratch::new("save");
        let save_dir = scratch.0.join("saved-rules");
        let mut app = headless(Box::new(native(save_dir.clone())), None, Vec::new());

        // Tune by hand: two weights and a parameter.
        tap(&mut app, &[KeyCode::Equal]);
        tap(&mut app, &[KeyCode::ArrowRight]);
        tap(&mut app, &[KeyCode::ShiftRight, KeyCode::Minus]);
        tap(&mut app, &[KeyCode::Tab]);
        tap(&mut app, &[KeyCode::ArrowDown]);
        tap(&mut app, &[KeyCode::Minus]);
        let tuned = state(&app).sim.rules().clone();
        let random = build_simulation(&small(), SEED).unwrap();
        assert_eq!(tuned.params().r_peak, 45.0);
        assert_ne!(tuned.matrix()[0], random.rules().matrix()[0]);
        assert_ne!(tuned.matrix()[1], random.rules().matrix()[1]);
        assert_eq!(tuned.matrix()[2..], random.rules().matrix()[2..]);

        tap(&mut app, &[KeyCode::KeyS]);
        let path = save_dir.join("random-7-001.toml");
        assert_eq!(controls(&app).status, format!("saved {}", path.display()));
        let loaded = gameofme_rules::load(&path).unwrap();
        assert_eq!(loaded.rules, tuned);
        assert_eq!(&loaded.rules, state(&app).sim.rules());
        assert_eq!(loaded.name, "random-7-001");
        let files: Vec<_> = std::fs::read_dir(&save_dir).unwrap().collect();
        assert_eq!(files.len(), 1, "one save, one file");

        // The milestone's "done when": the saved file's rules, scored by the runner.
        let settings = gameofme_runner::RunSettings {
            world: (506.0, 285.0),
            particles: 100,
            steps: 200,
            burn_in: 100,
            seeds: vec![1, 2],
            ..gameofme_runner::RunSettings::defaults_for(&loaded.rules)
        };
        let report = gameofme_runner::run(&loaded.rules, &settings).unwrap();
        assert_eq!(report.runs.len(), 2);
        assert_eq!(report.colours, 6);
        assert_eq!(report.settings.seeds, [1, 2]);
        assert_eq!(report.settings.particles, 100);
        assert_eq!(report.settings.steps, 200);
        assert_eq!(report.settings.samples, 2);
        for (run, seed) in report.runs.iter().zip([1, 2]) {
            assert_eq!(run.seed, seed);
            let speed = run.metrics.mean_speed;
            assert!(speed.mean.is_finite() && speed.mean > 0.0, "{speed:?}");
            assert!(speed.max <= 200.0 * (1.0 + 1e-6), "{speed:?}");
        }
        // The score is the score of the rules on screen, and the same every time.
        assert_eq!(gameofme_runner::run(&tuned, &settings).unwrap(), report);
        // The edit is what was scored: the unedited weights score differently.
        let unedited = gameofme_runner::run(random.rules(), &settings).unwrap();
        assert_ne!(unedited.runs, report.runs);

        // A second save after another edit takes the next number and leaves the first alone.
        let first = std::fs::read(&path).unwrap();
        tap(&mut app, &[KeyCode::Equal]);
        tap(&mut app, &[KeyCode::KeyS]);
        let second = save_dir.join("random-7-002.toml");
        assert_eq!(
            &gameofme_rules::load(&second).unwrap().rules,
            state(&app).sim.rules()
        );
        assert_eq!(std::fs::read(&path).unwrap(), first);
    }

    #[test]
    fn s_with_a_save_directory_that_is_a_file_reports_the_failure() {
        let scratch = Scratch::new("blocked");
        let blocked = scratch.0.join("saved-rules");
        std::fs::write(&blocked, "not a directory").unwrap();
        let mut app = headless(Box::new(native(blocked.clone())), None, Vec::new());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));

        tap(&mut app, &[KeyCode::Equal]);
        let rules = state(&app).sim.rules().clone();
        tap(&mut app, &[KeyCode::KeyS]);
        let status = controls(&app).status.clone();
        assert!(status.starts_with("save failed: "), "{status}");
        assert!(status.contains("saved-rules"), "{status}");
        assert_eq!(status.lines().count(), 1, "{status}");
        assert_eq!(controls(&app).last_saved, None);
        assert_eq!(state(&app).sim.rules(), &rules);
        assert_eq!(std::fs::read(&blocked).unwrap(), b"not a directory");
        assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 1);
        // The simulation carries on.
        let before = state(&app).sim.step_count();
        app.update();
        app.update();
        assert_eq!(state(&app).sim.step_count(), before + 2);
    }

    // --- reproducibility ---

    #[test]
    fn shift_r_after_edits_runs_what_the_saved_file_runs_from_that_seed() {
        let host = MemoryHost::default();
        let mut app = headless(Box::new(host.clone()), None, Vec::new());
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));

        // Five nudges, at different steps of the run.
        let presses: [&[KeyCode]; 9] = [
            &[KeyCode::Equal],
            &[KeyCode::ArrowDown],
            &[KeyCode::Minus],
            &[KeyCode::ArrowRight],
            &[KeyCode::ShiftLeft, KeyCode::Equal],
            &[KeyCode::Tab],
            &[KeyCode::Minus],
            &[KeyCode::ArrowDown],
            &[KeyCode::ShiftLeft, KeyCode::Equal],
        ];
        for pressed in presses {
            tap(&mut app, pressed);
            app.update();
            app.update();
        }
        assert!(state(&app).sim.step_count() > 20);
        tap(&mut app, &[KeyCode::KeyS]);
        let saved = host.saved();
        let saved_rules = gameofme_rules::parse(&saved[0].1).unwrap().rules;
        assert_eq!(&saved_rules, state(&app).sim.rules());
        let random = build_simulation(&small(), SEED).unwrap();
        let changed = saved_rules
            .matrix()
            .iter()
            .zip(random.rules().matrix())
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(changed, 3, "three weights were nudged");
        assert_eq!(saved_rules.params().r_repel, 20.0);
        assert_eq!(saved_rules.params().r_peak, 51.0);

        // Shift+R: the same seed from step 0. Time stops for the frame of the key so the
        // restarted run is counted from its first step.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
        assert_eq!(state(&app).seed, SEED);
        assert_eq!(state(&app).sim.step_count(), 0);
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        while state(&app).sim.step_count() < 30 {
            app.update();
        }

        // What `--rules <saved file> 7` builds, stepped 30 times.
        let mut twin = build_simulation_with_rules(&small(), SEED, &saved_rules).unwrap();
        for _ in 0..30 {
            twin.step();
        }
        assert_eq!(state(&app).sim.step_count(), 30);
        assert_eq!(state(&app).sim.particles(), twin.particles());
        assert_eq!(state(&app).sim.rules(), twin.rules());
    }

    // --- conversions (milestone 7) ---

    /// A converting rule file as text: three colours, each converting the next.
    const CYCLE_TOML: &str = r#"format = 2
name = "cycle"
description = "Three colours; each converts the next on contact."

matrix = [
    [ 0.3,  0.6, -0.4],
    [-0.4,  0.3,  0.6],
    [ 0.6, -0.4,  0.3],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0

[conversion]
radius = 20.0
rules = [
    { by = 0, from = 1, to = 0, probability = 0.2 },
    { by = 1, from = 2, to = 1, probability = 0.2 },
    { by = 2, from = 0, to = 2, probability = 0.2 },
]
"#;

    /// A three-colour rule file without conversions.
    const PLAIN_TOML: &str = r#"format = 1
name = "plain"
description = "Three colours, no conversions."

matrix = [
    [ 0.4,  0.7, -0.5],
    [-0.5,  0.4,  0.7],
    [ 0.7, -0.5,  0.4],
]

[params]
r_repel = 25.0
r_peak = 50.0
r_attract = 75.0
force_strength = 100.0
friction = 2.0
max_speed = 200.0
"#;

    /// The rule set of [`CYCLE_TOML`], checked against values written out here.
    fn cycle() -> RuleSet {
        let rules = gameofme_rules::parse(CYCLE_TOML).unwrap().rules;
        let conversions = rules.conversions().expect("the cycle converts");
        assert_eq!(conversions.radius(), 20.0);
        let expected: Vec<Conversion> = [(0, 1, 0), (1, 2, 1), (2, 0, 2)]
            .into_iter()
            .map(|(by, from, to)| Conversion {
                by,
                from,
                to,
                probability: 0.2,
                gain: 0.0,
            })
            .collect();
        assert_eq!(conversions.rules(), expected);
        rules
    }

    /// A host without files whose library is `plain`, then `cycle`.
    fn converting_host(args: &[&str]) -> MemoryHost {
        MemoryHost {
            args: args.iter().map(|arg| arg.to_string()).collect(),
            library: vec![
                ("plain".to_owned(), PLAIN_TOML.to_owned()),
                ("cycle".to_owned(), CYCLE_TOML.to_owned()),
            ],
            ..MemoryHost::default()
        }
    }

    /// The library as start-up reads it from [`converting_host`]: `plain`, then `cycle`.
    fn converting_library() -> Vec<LibraryEntry> {
        let crate::Launch::Run(setup) = crate::setup_from_args(&converting_host(&[])).unwrap()
        else {
            panic!("no arguments ask for a run");
        };
        assert_eq!(setup.status, "library: 2 entries");
        setup.library.clone()
    }

    /// A small world at about the default density times seven, so that particles are in
    /// contact from the first steps and colours change at once.
    fn dense() -> SimConfig {
        SimConfig {
            world_width: 400.0,
            world_height: 225.0,
            particles: 200,
            ..SimConfig::default()
        }
    }

    fn counts(state: &SimState) -> Vec<u32> {
        gameofme_sim::colour_counts(state.sim.particles(), state.sim.rules().colours())
    }

    /// What `--rules <file> <seed>` builds in `config`: the core's own constructor.
    fn from_seed(config: &SimConfig, rules: &RuleSet, seed: u64) -> gameofme_sim::Simulation {
        gameofme_sim::Simulation::from_seed(
            gameofme_sim::World::new(config.world_width, config.world_height).unwrap(),
            rules.clone(),
            config.particles,
            1.0_f32 / 60.0,
            seed,
        )
        .unwrap()
    }

    /// The colours of every particle after each of steps `0..=steps`.
    fn colour_history(mut sim: gameofme_sim::Simulation, steps: u64) -> Vec<Vec<u8>> {
        let mut history = vec![sim.particles().colours().to_vec()];
        for _ in 0..steps {
            sim.step();
            history.push(sim.particles().colours().to_vec());
        }
        history
    }

    /// Runs the app at one step per frame until `steps` steps are taken and returns the
    /// colours after each of steps `0..=steps`. The simulation must be at step 0.
    fn app_colour_history(app: &mut App, steps: u64) -> Vec<Vec<u8>> {
        assert_eq!(state(app).sim.step_count(), 0);
        let mut history = vec![state(app).sim.particles().colours().to_vec()];
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        while state(app).sim.step_count() < steps {
            let before = state(app).sim.step_count();
            app.update();
            let now = state(app).sim.step_count();
            assert!(now <= before + 1, "more than one step in a frame");
            if now > before {
                history.push(state(app).sim.particles().colours().to_vec());
            }
        }
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        history
    }

    #[test]
    fn a_library_switch_carries_the_conversions_there_away_and_back() {
        let cycle = cycle();
        let plain = gameofme_rules::parse(PLAIN_TOML).unwrap().rules;
        let mut state = state_with(None);
        let mut controls = controls_for(&state, converting_library());
        let host = MemoryHost::default();
        assert_eq!(state.sim.rules().conversions(), None);

        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(state.sim.rules(), &plain);
        assert_eq!(state.sim.rules().conversions(), None);

        // There.
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.status, "library: cycle (2 of 2)");
        assert_eq!(state.sim.rules(), &cycle);
        assert_eq!(state.sim.rules().conversions(), cycle.conversions());
        assert_eq!(state.rules.as_ref(), Some(&cycle));
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.sim.chance_seed(), SEED);
        assert_pinned_rules_are_in_force(&state);

        // Away: the conversions do not stick to the next entry.
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(state.sim.rules(), &plain);
        assert_eq!(state.sim.rules().conversions(), None);
        assert_eq!(state.rules.as_ref(), Some(&plain));

        // And back, by wrapping round the other way.
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(controls.library_index, Some(1));
        assert_eq!(state.sim.rules(), &cycle);
        assert_eq!(state.rules.as_ref(), Some(&cycle));
        assert_eq!(state.sim.chance_seed(), SEED);
        assert_pinned_rules_are_in_force(&state);
    }

    #[test]
    fn nudges_and_randomise_keep_the_conversions_of_a_library_entry() {
        let cycle = cycle();
        let mut state = state_with(None);
        let mut controls = controls_for(&state, converting_library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Library(2));
        assert_eq!(state.sim.rules(), &cycle);
        state.sim.step();
        let particles = state.sim.particles().clone();

        // A weight.
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        assert_eq!(controls.status, "force on colour 0 from colour 0 = 0.4");
        assert_eq!(state.sim.rules().matrix()[0], 0.4);
        assert_eq!(state.sim.rules().matrix()[1..], cycle.matrix()[1..]);
        assert_eq!(state.sim.rules().params(), cycle.params());
        assert_eq!(state.sim.rules().conversions(), cycle.conversions());

        // Every parameter, down the list.
        apply_action(&mut state, &mut controls, &host, Action::ToggleFocus);
        for field in ParamField::ALL {
            assert_eq!(controls.cursor, Target::Param(field));
            let before = field.get(state.sim.rules().params());
            apply_action(&mut state, &mut controls, &host, Action::Nudge(Down, Fine));
            assert_ne!(field.get(state.sim.rules().params()), before, "{field:?}");
            assert_eq!(state.sim.rules().conversions(), cycle.conversions());
            apply_action(
                &mut state,
                &mut controls,
                &host,
                Action::MoveCursor { dx: 0, dy: 1 },
            );
        }
        // Nudges keep the particles, the step count and the chance seed.
        assert_eq!(state.sim.particles(), &particles);
        assert_eq!(state.sim.step_count(), 1);
        assert_eq!(state.sim.chance_seed(), SEED);
        assert!(controls.edited);
        assert_pinned_rules_are_in_force(&state);
        let nudged = state.sim.rules().clone();

        // `N`, twice because of the unsaved edits: new weights, everything else kept.
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.status, UNSAVED_STATUS);
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.status, "random weights, rule seed 8");
        let drawn = RuleSet::random(3, *nudged.params(), &mut Rng::new(8)).unwrap();
        assert_eq!(state.sim.rules().matrix(), drawn.matrix());
        assert_eq!(state.sim.rules().params(), nudged.params());
        assert_eq!(state.sim.rules().conversions(), cycle.conversions());
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.sim.chance_seed(), SEED);
        assert_pinned_rules_are_in_force(&state);

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.status, "random weights, rule seed 9");
        assert_eq!(state.sim.rules().conversions(), cycle.conversions());
    }

    #[test]
    fn randomise_without_conversions_draws_what_it_drew_before_conversions_existed() {
        // The weights `N` gives are those of `RuleSet::random` for the rule seed, and the
        // whole rule set equals it: nothing else was added.
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        let expected = RuleSet::random(3, Params::default(), &mut Rng::new(8)).unwrap();
        assert_eq!(state.sim.rules(), &expected);
        assert_eq!(state.sim.rules().conversions(), None);
    }

    #[test]
    fn r_attract_nudged_down_stops_at_the_contact_radius_like_any_other_limit() {
        let tight = Params {
            r_peak: 30.0,
            r_attract: 45.0,
            ..Params::default()
        };
        let rules = cycle().with_params(tight).unwrap();
        let rules = rules
            .with_conversions(Some(
                ConversionSet::new(40.0, rules.conversions().unwrap().rules().to_vec()).unwrap(),
            ))
            .unwrap();
        let mut state = state_with(Some(rules.clone()));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        controls.cursor = Target::Param(ParamField::RAttract);

        apply_action(
            &mut state,
            &mut controls,
            &host,
            Action::Nudge(Down, Coarse),
        );
        assert_eq!(controls.status, "r_attract = 40.0");
        assert_eq!(state.sim.rules().params().r_attract, 40.0);
        let at_limit = state.sim.rules().clone();
        assert_eq!(at_limit.conversions(), rules.conversions());

        for step in [Coarse, Fine] {
            apply_action(&mut state, &mut controls, &host, Action::Nudge(Down, step));
            // The wording of a limit, not the core's refusal, and it says which limit:
            // `r_peak` is 30, so the parameter rows alone do not explain a stop at 40.
            assert_eq!(
                controls.status,
                "r_attract stays at 40.0 (the conversion radius)"
            );
            assert_eq!(state.sim.rules(), &at_limit);
        }
        // `r_peak` is still free below it, and `r_attract` goes back up.
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Fine));
        assert_eq!(controls.status, "r_attract = 41.0");
        assert_pinned_rules_are_in_force(&state);
    }

    #[test]
    fn a_stop_at_r_peak_or_at_any_other_limit_gives_no_reason() {
        // The cycle as it is: the contact radius (20) is below `r_peak` (50), so `r_attract`
        // stops at `r_peak` and the status is what it is without conversions.
        for rules in [cycle(), three_colours()] {
            let mut state = state_with(Some(rules));
            let mut controls = controls_for(&state, Vec::new());
            let host = MemoryHost::default();
            controls.cursor = Target::Param(ParamField::RAttract);
            for _ in 0..5 {
                apply_action(
                    &mut state,
                    &mut controls,
                    &host,
                    Action::Nudge(Down, Coarse),
                );
            }
            assert_eq!(state.sim.rules().params().r_attract, 50.0);
            apply_action(
                &mut state,
                &mut controls,
                &host,
                Action::Nudge(Down, Coarse),
            );
            assert_eq!(controls.status, "r_attract stays at 50.0");

            // The other limits of a converting rule set read as before too.
            controls.cursor = Target::Param(ParamField::RPeak);
            apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
            assert_eq!(controls.status, "r_peak stays at 50.0");
            controls.cursor = Target::Param(ParamField::RAttract);
            for _ in 0..50 {
                apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
            }
            apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
            assert_eq!(controls.status, "r_attract stays at 300.0");
        }
    }

    #[test]
    fn a_save_after_n_on_a_converting_rule_set_says_the_conversions_were_kept() {
        let cycle = cycle();
        let mut state = state_with(Some(cycle.clone()));
        let mut controls = controls_for(&state, Vec::new());
        controls.origin = Origin::Named {
            name: "cycle".to_owned(),
        };
        let host = MemoryHost::default();

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.origin, Origin::Random { rule_seed: 8 });
        assert_eq!(state.sim.rules().conversions(), cycle.conversions());
        apply_action(&mut state, &mut controls, &host, Action::Save);

        // The file name scheme is unchanged; the description carries what the name cannot.
        assert_eq!(controls.status, "saved memory:random-8-001.toml");
        let saved = host.saved();
        assert_eq!(saved[0].0, "random-8-001.toml");
        let file = gameofme_rules::parse(&saved[0].1).unwrap();
        assert_eq!(file.name, "random-8-001");
        assert_eq!(
            file.description,
            "Saved from the gameofme app. Started from random weights (rule seed 8) with the \
             conversions of the rule set before them. App seed 7."
        );
        assert_eq!(file.rules.conversions(), cycle.conversions());

        // Edited by hand afterwards: both facts are in the description.
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let saved = host.saved();
        assert_eq!(saved[1].0, "random-8-002.toml");
        assert_eq!(
            gameofme_rules::parse(&saved[1].1).unwrap().description,
            "Saved from the gameofme app. Started from random weights (rule seed 8) with the \
             conversions of the rule set before them, then edited by hand. App seed 7."
        );
    }

    #[test]
    fn the_description_of_a_save_mentions_conversions_for_a_random_origin_only() {
        let random = Origin::Random { rule_seed: 9 };
        let named = Origin::Named {
            name: "cycle".to_owned(),
        };
        assert_eq!(
            save_description(&random, false, 7, &with_parts(false, false, false)),
            "Saved from the gameofme app. Started from random weights (rule seed 9). App seed 7."
        );
        assert_eq!(
            save_description(&random, false, 7, &with_parts(true, false, false)),
            "Saved from the gameofme app. Started from random weights (rule seed 9) with the \
             conversions of the rule set before them. App seed 7."
        );
        // A named origin's conversions are its own: nothing to add.
        for converts in [false, true] {
            assert_eq!(
                save_description(&named, true, 7, &with_parts(converts, false, false)),
                "Saved from the gameofme app. Started from cycle, then edited by hand. App \
                 seed 7."
            );
        }
    }

    #[test]
    fn a_rule_set_too_large_to_load_again_is_not_saved_and_the_status_says_why() {
        // Every `(by, from)` pair of 256 colours with nine-digit probabilities: 4,570,836
        // bytes of text with this save's description, against the 4,194,304 a rule file
        // may have.
        let list: Vec<Conversion> = (0..256usize)
            .flat_map(|by| (0..256usize).map(move |from| (by, from)))
            .map(|(by, from)| Conversion {
                by,
                from,
                to: (from + 1) % 256,
                probability: 0.123_456_79,
                gain: 0.0,
            })
            .collect();
        let rules = RuleSet::new(256, vec![0.5; 256 * 256], Params::default())
            .unwrap()
            .with_conversions(Some(ConversionSet::new(20.0, list).unwrap()))
            .unwrap();
        let mut state = state_with(Some(rules.clone()));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();

        apply_action(&mut state, &mut controls, &host, Action::Save);
        assert_eq!(
            controls.status,
            "save failed: the text written for start-001 is too large: 4570836 bytes; a rule \
             file may be at most 4194304 bytes, so it could not be loaded again and is not saved"
        );
        assert!(host.saved().is_empty());
        assert_eq!(controls.last_saved, None);
        assert_eq!(state.sim.rules(), &rules);
    }

    #[test]
    fn s_after_a_nudge_saves_the_conversions_and_the_text_parses_back_equal() {
        let cycle = cycle();
        let host = MemoryHost::default();
        let mut app = headless(Box::new(host.clone()), None, converting_library());
        tap(&mut app, &[KeyCode::BracketRight]);
        tap(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(state(&app).sim.rules(), &cycle);
        tap(&mut app, &[KeyCode::Equal]);
        tap(&mut app, &[KeyCode::KeyS]);

        assert_eq!(controls(&app).status, "saved memory:cycle-001.toml");
        let saved = host.saved();
        assert_eq!(saved.len(), 1);
        let (file_name, text) = &saved[0];
        assert_eq!(file_name, "cycle-001.toml");
        assert!(text.contains("\nformat = 2\n"), "{text}");
        assert!(text.contains("\n[conversion]\n"), "{text}");
        assert!(text.contains("radius = 20.0"), "{text}");
        assert!(
            text.contains("{ by = 2, from = 0, to = 2, probability = 0.2 }"),
            "{text}"
        );
        let file = gameofme_rules::parse(text).unwrap();
        assert_eq!(&file.rules, state(&app).sim.rules());
        assert_eq!(file.rules.conversions(), cycle.conversions());
        assert_ne!(file.rules, cycle, "the nudge is in the save");
        assert_eq!(file.rules.matrix()[0], 0.4);
        assert_eq!(gameofme_rules::format_of(&file.rules), 2);

        // A save of the same entry without its conversions would be format 1: the table is
        // what makes the difference.
        tap(&mut app, &[KeyCode::BracketLeft]);
        tap(&mut app, &[KeyCode::KeyS]);
        let saved = host.saved();
        assert_eq!(saved[1].0, "plain-001.toml");
        assert!(!saved[1].1.contains("[conversion]"));
        assert!(saved[1].1.contains("\nformat = 1\n"));
    }

    #[test]
    fn from_random_rules_a_converting_entry_takes_the_run_s_seed_as_chance_seed() {
        let cycle = cycle();
        let config = dense();
        let host = Box::new(MemoryHost::default());
        let mut app = headless_in(config, host, None, converting_library());
        assert!(state(&app).rules.is_none(), "random-rules mode");
        assert_eq!(state(&app).sim.chance_seed(), SEED);

        // `]` twice: the switch itself rebuilds at the current seed.
        tap(&mut app, &[KeyCode::BracketRight]);
        tap(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(state(&app).sim.rules(), &cycle);
        assert_eq!(state(&app).seed, SEED);
        assert_eq!(state(&app).sim.chance_seed(), SEED);
        let steps = 60;
        let seven = app_colour_history(&mut app, steps);
        assert_eq!(
            seven,
            colour_history(from_seed(&config, &cycle, SEED), steps)
        );

        // `R`: the next seed, and its own conversion history.
        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 8);
        assert_eq!(state(&app).sim.rules(), &cycle);
        assert_eq!(state(&app).sim.chance_seed(), 8);
        let eight = app_colour_history(&mut app, steps);
        assert_eq!(eight, colour_history(from_seed(&config, &cycle, 8), steps));
        assert_ne!(eight[0], eight[steps as usize], "no colour changed");
        assert_ne!(eight, seven);
        // The chance seed is what the run's seed, and not 0 or the seed before, gives: the
        // same spawn with another chance seed converts other particles.
        for other in [0, SEED] {
            let twin = from_seed(&config, &cycle, 8).with_chance_seed(other);
            assert_eq!(twin.particles().colours(), &eight[0][..]);
            assert_ne!(colour_history(twin, steps), eight, "chance seed {other}");
        }

        // `Shift+R`: the same colours, step for step.
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::KeyR]);
        assert_eq!(state(&app).seed, 8);
        assert_eq!(state(&app).sim.chance_seed(), 8);
        assert_eq!(app_colour_history(&mut app, steps), eight);

        // The next seed again has a history of its own.
        tap(&mut app, &[KeyCode::KeyR]);
        assert_eq!(state(&app).sim.chance_seed(), 9);
        let nine = app_colour_history(&mut app, steps);
        assert_eq!(nine, colour_history(from_seed(&config, &cycle, 9), steps));
        assert_ne!(nine, eight);
    }

    #[test]
    fn a_converting_rule_set_in_the_app_reproduces_the_core_and_the_runner() {
        let cycle = cycle();
        let config = dense();
        let steps: u64 = 120;
        let host = Box::new(MemoryHost::default());
        let mut app = headless_in(config, host, Some(cycle.clone()), Vec::new());
        assert_eq!(state(&app).sim.chance_seed(), SEED);

        // The reference: `Simulation::from_seed`, stepped directly.
        let mut twin = from_seed(&config, &cycle, SEED);
        let mut expected = vec![gameofme_sim::colour_counts(twin.particles(), 3)];
        for _ in 0..steps {
            twin.step();
            expected.push(gameofme_sim::colour_counts(twin.particles(), 3));
        }
        assert_ne!(expected[0], expected[steps as usize], "nothing converted");
        assert!(
            expected
                .iter()
                .all(|counts| counts.iter().sum::<u32>() == 200)
        );

        // The app: run, pause, single-step, wait, resume. Every state it passes through is
        // recorded under its step count.
        let mut seen = std::collections::BTreeMap::new();
        let mut record = |app: &App| {
            let state = state(app);
            let step = state.sim.step_count();
            let now = counts(state);
            assert_eq!(now, expected[step as usize], "step {step}");
            seen.insert(step, now);
        };
        record(&app);
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        while state(&app).sim.step_count() < 40 {
            app.update();
            record(&app);
        }
        tap(&mut app, &[KeyCode::Space]);
        record(&app);
        assert!(state(&app).paused);
        let paused_at = state(&app).sim.step_count();
        for _ in 0..5 {
            app.update();
            record(&app);
        }
        assert_eq!(state(&app).sim.step_count(), paused_at);
        for press in 1..=7 {
            tap(&mut app, &[KeyCode::Period]);
            record(&app);
            assert_eq!(state(&app).sim.step_count(), paused_at + press);
            app.update();
            record(&app);
        }
        tap(&mut app, &[KeyCode::Space]);
        record(&app);
        assert!(!state(&app).paused);
        while state(&app).sim.step_count() < steps {
            app.update();
            record(&app);
        }
        assert_eq!(seen.len() as u64, steps + 1, "every step was seen");
        assert_eq!(state(&app).sim.particles(), twin.particles());
        assert_eq!(state(&app).generation, 0);

        // The runner, for the same seed, rules, particle count and world.
        let settings = gameofme_runner::RunSettings {
            world: (config.world_width, config.world_height),
            particles: config.particles,
            steps,
            burn_in: 60,
            seeds: vec![SEED],
            population_every: Some(10),
            ..gameofme_runner::RunSettings::defaults_for(&cycle)
        };
        let report = gameofme_runner::run(&cycle, &settings).unwrap();
        let population = report.runs[0].population.as_ref().unwrap();
        assert_eq!(population.every, 10);
        assert_eq!(population.counts.len(), 3);
        for (colour, series) in population.counts.iter().enumerate() {
            assert_eq!(series.len(), 13);
            for (record, &count) in series.iter().enumerate() {
                let step = record as u64 * 10;
                assert_eq!(count, seen[&step][colour], "colour {colour}, step {step}");
            }
        }
    }

    // --- energy (milestone 7, stage 2) ---

    /// The example of design section 12.4, built in memory: predator (0), prey (1), grass
    /// (2). Predators turn prey into predators and gain 1.5; a predator starves to grass
    /// and grass to prey.
    fn chain() -> RuleSet {
        let energy =
            EnergySet::new(vec![3.0, 0.0, 6.0], vec![1.0, 0.0, 1.0], vec![2, 1, 1]).unwrap();
        let eat = Conversion {
            by: 0,
            from: 1,
            to: 0,
            probability: 0.008,
            gain: 1.5,
        };
        RuleSet::new(3, vec![0.0; 9], Params::default())
            .unwrap()
            .with_energy(Some(energy))
            .unwrap()
            .with_conversions(Some(ConversionSet::new(60.0, vec![eat]).unwrap()))
            .unwrap()
    }

    /// Checks that `rules` carries exactly the table and the rule of [`chain`], against
    /// values written out here and not against another rule set.
    fn assert_energy_and_gains_of_the_chain(rules: &RuleSet) {
        let energy = rules.energy().expect("the energy table was dropped");
        assert_eq!(energy.initial(), [3.0, 0.0, 6.0]);
        assert_eq!(energy.drain(), [1.0, 0.0, 1.0]);
        assert_eq!(energy.starve_to(), [2, 1, 1]);
        let conversions = rules.conversions().expect("the conversions were dropped");
        assert_eq!(conversions.radius(), 60.0);
        assert_eq!(
            conversions.rules(),
            [Conversion {
                by: 0,
                from: 1,
                to: 0,
                probability: 0.008,
                gain: 1.5,
            }]
        );
    }

    /// A library built in memory: `plain` (three colours, nothing else), then `chain`.
    fn energy_library() -> Vec<LibraryEntry> {
        let entry = |name: &str, rules| LibraryEntry {
            name: name.to_owned(),
            rules,
        };
        vec![entry("plain", three_colours()), entry("chain", chain())]
    }

    /// One save as a host received it.
    #[derive(Debug, Clone, PartialEq)]
    struct Received {
        base: String,
        description: String,
        rules: RuleSet,
    }

    /// A host that keeps what `save` was handed, the rule set as a value: what the app
    /// passes on, apart from any file format. It has no arguments and no library. A clone
    /// shares the saves.
    #[derive(Debug, Clone, Default)]
    struct RecordingHost {
        received: std::sync::Arc<std::sync::Mutex<Vec<Received>>>,
    }

    impl RecordingHost {
        fn received(&self) -> Vec<Received> {
            self.received.lock().unwrap().clone()
        }
    }

    impl Host for RecordingHost {
        fn args(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }

        fn load_rules(&self, value: &str) -> Result<(RuleSet, String), String> {
            Err(format!("no library entry named {value}"))
        }

        fn library(&self) -> Result<Vec<crate::host::LibraryFile>, String> {
            Ok(Vec::new())
        }

        fn save(&self, base: &str, description: &str, rules: &RuleSet) -> Result<String, String> {
            let mut received = self.received.lock().unwrap();
            received.push(Received {
                base: base.to_owned(),
                description: description.to_owned(),
                rules: rules.clone(),
            });
            Ok(format!("recorded:{base}-{:03}", received.len()))
        }
    }

    #[test]
    fn a_library_switch_carries_the_energy_and_the_gains_there_away_and_back() {
        let chain = chain();
        let mut state = state_with(None);
        let mut controls = controls_for(&state, energy_library());
        let host = MemoryHost::default();
        assert_eq!(state.sim.rules().energy(), None);

        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(state.sim.rules(), &three_colours());
        assert_eq!(state.sim.rules().energy(), None);

        // There.
        apply_action(&mut state, &mut controls, &host, Action::Library(1));
        assert_eq!(controls.status, "library: chain (2 of 2)");
        assert_eq!(state.sim.rules(), &chain);
        assert_energy_and_gains_of_the_chain(state.sim.rules());
        assert_eq!(state.rules.as_ref(), Some(&chain));
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.sim.chance_seed(), SEED);
        assert_pinned_rules_are_in_force(&state);

        // Away: neither the table nor the conversions stick to the next entry.
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(state.sim.rules(), &three_colours());
        assert_eq!(state.sim.rules().energy(), None);
        assert_eq!(state.sim.rules().conversions(), None);

        // And back, by wrapping round the other way.
        apply_action(&mut state, &mut controls, &host, Action::Library(-1));
        assert_eq!(controls.library_index, Some(1));
        assert_eq!(state.sim.rules(), &chain);
        assert_energy_and_gains_of_the_chain(state.sim.rules());
        assert_pinned_rules_are_in_force(&state);
    }

    #[test]
    fn nudges_and_randomise_keep_the_energy_and_the_gains_of_a_library_entry() {
        let chain = chain();
        let mut state = state_with(None);
        let mut controls = controls_for(&state, energy_library());
        let host = MemoryHost::default();
        apply_action(&mut state, &mut controls, &host, Action::Library(2));
        assert_eq!(state.sim.rules(), &chain);
        let particles = state.sim.particles().clone();

        // A weight.
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        assert_eq!(controls.status, "force on colour 0 from colour 0 = 0.1");
        assert_eq!(state.sim.rules().matrix()[0], 0.1);
        assert_eq!(state.sim.rules().matrix()[1..], chain.matrix()[1..]);
        assert_eq!(state.sim.rules().params(), chain.params());
        assert_energy_and_gains_of_the_chain(state.sim.rules());

        // Every parameter, down the list.
        apply_action(&mut state, &mut controls, &host, Action::ToggleFocus);
        for field in ParamField::ALL {
            assert_eq!(controls.cursor, Target::Param(field));
            let before = field.get(state.sim.rules().params());
            apply_action(&mut state, &mut controls, &host, Action::Nudge(Down, Fine));
            assert_ne!(field.get(state.sim.rules().params()), before, "{field:?}");
            assert_energy_and_gains_of_the_chain(state.sim.rules());
            apply_action(
                &mut state,
                &mut controls,
                &host,
                Action::MoveCursor { dx: 0, dy: 1 },
            );
        }
        // Nudges keep the particles, the step count and the chance seed.
        assert_eq!(state.sim.particles(), &particles);
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.sim.chance_seed(), SEED);
        assert!(controls.edited);
        assert_pinned_rules_are_in_force(&state);
        let nudged = state.sim.rules().clone();

        // `N`, twice because of the unsaved edits: new weights, everything else kept.
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.status, UNSAVED_STATUS);
        assert_eq!(state.sim.rules(), &nudged);
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.status, "random weights, rule seed 8");
        let drawn = RuleSet::random(3, *nudged.params(), &mut Rng::new(8)).unwrap();
        assert_eq!(state.sim.rules().matrix(), drawn.matrix());
        assert_eq!(state.sim.rules().params(), nudged.params());
        assert_energy_and_gains_of_the_chain(state.sim.rules());
        assert_eq!(state.sim.step_count(), 0);
        assert_eq!(state.sim.chance_seed(), SEED);
        assert_pinned_rules_are_in_force(&state);

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.status, "random weights, rule seed 9");
        assert_energy_and_gains_of_the_chain(state.sim.rules());
    }

    #[test]
    fn r_attract_of_a_rule_set_with_energy_still_stops_at_the_contact_radius() {
        // The chain's contact radius (60) is above `r_peak` (50): the limit of stage 1
        // holds with an energy table, and the table is there at the limit.
        let mut state = state_with(Some(chain()));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();
        controls.cursor = Target::Param(ParamField::RAttract);
        for _ in 0..3 {
            apply_action(
                &mut state,
                &mut controls,
                &host,
                Action::Nudge(Down, Coarse),
            );
        }
        assert_eq!(state.sim.rules().params().r_attract, 60.0);
        apply_action(
            &mut state,
            &mut controls,
            &host,
            Action::Nudge(Down, Coarse),
        );
        assert_eq!(
            controls.status,
            "r_attract stays at 60.0 (the conversion radius)"
        );
        assert_energy_and_gains_of_the_chain(state.sim.rules());
        assert_pinned_rules_are_in_force(&state);
    }

    #[test]
    fn a_save_hands_the_host_the_energy_and_the_gains_of_the_rules_in_force() {
        let mut state = state_with(Some(chain()));
        let mut controls = controls_for(&state, Vec::new());
        controls.origin = Origin::Named {
            name: "chain".to_owned(),
        };
        let host = RecordingHost::default();

        // As loaded: the whole rule set, under the entry's name.
        apply_action(&mut state, &mut controls, &host, Action::Save);
        assert_eq!(controls.status, "saved recorded:chain-001");
        let received = host.received();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].base, "chain");
        assert_eq!(
            received[0].description,
            "Saved from the gameofme app. Started from chain. App seed 7."
        );
        assert_eq!(received[0].rules, chain());
        assert_energy_and_gains_of_the_chain(&received[0].rules);

        // After a nudge: the nudge is in the save, and so are the table and the gain.
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let received = host.received();
        assert_eq!(received.len(), 2);
        assert_eq!(
            received[1].description,
            "Saved from the gameofme app. Started from chain, then edited by hand. App seed 7."
        );
        assert_eq!(&received[1].rules, state.sim.rules());
        assert_ne!(received[1].rules, chain(), "the nudge is in the save");
        assert_eq!(received[1].rules.matrix()[0], 0.1);
        assert_energy_and_gains_of_the_chain(&received[1].rules);

        // After `N`: random weights, and the description says what else the file holds.
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(controls.origin, Origin::Random { rule_seed: 8 });
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let received = host.received();
        assert_eq!(received.len(), 3);
        assert_eq!(received[2].base, "random-8");
        assert_eq!(
            received[2].description,
            "Saved from the gameofme app. Started from random weights (rule seed 8) with the \
             conversions and the energy rules of the rule set before them. App seed 7."
        );
        assert_eq!(&received[2].rules, state.sim.rules());
        assert_energy_and_gains_of_the_chain(&received[2].rules);

        // The same rule set again is not saved twice, energy or not.
        apply_action(&mut state, &mut controls, &host, Action::Save);
        assert_eq!(host.received().len(), 3);
        assert_eq!(controls.status, "already saved as recorded:random-8-003");
    }

    #[test]
    fn a_save_after_n_on_energy_without_conversions_names_the_energy_rules_alone() {
        let energy = EnergySet::new(vec![2.0, 2.0, 2.0], vec![1.0, 1.0, 1.0], vec![1, 2, 0]);
        let decay = three_colours().with_energy(Some(energy.unwrap())).unwrap();
        let mut state = state_with(Some(decay.clone()));
        let mut controls = controls_for(&state, Vec::new());
        let host = RecordingHost::default();

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(state.sim.rules().energy(), decay.energy());
        assert_eq!(state.sim.rules().conversions(), None);
        apply_action(&mut state, &mut controls, &host, Action::Nudge(Up, Coarse));
        apply_action(&mut state, &mut controls, &host, Action::Save);
        let received = host.received();
        assert_eq!(
            received[0].description,
            "Saved from the gameofme app. Started from random weights (rule seed 8) with the \
             energy rules of the rule set before them, then edited by hand. App seed 7."
        );
        assert_eq!(received[0].rules.energy(), decay.energy());
        assert_eq!(&received[0].rules, state.sim.rules());
    }

    /// Three colours with the parts asked for.
    fn with_parts(converts: bool, has_energy: bool, adapts: bool) -> RuleSet {
        let convert = Conversion {
            by: 0,
            from: 1,
            to: 0,
            probability: 0.5,
            gain: 0.0,
        };
        let conversions = ConversionSet::new(20.0, vec![convert]).unwrap();
        let energy = EnergySet::new(vec![1.0; 3], vec![1.0; 3], vec![1, 2, 0]).unwrap();
        let adaptation = Adaptation {
            low: 0.4,
            high: 0.6,
            every: 20,
            integral_gain: 0.06,
            proportional_gain: 0.1,
            bias_limit: 2.0,
        };
        three_colours()
            .with_energy(has_energy.then_some(energy))
            .unwrap()
            .with_conversions(converts.then_some(conversions))
            .unwrap()
            .with_adaptation(adapts.then_some(adaptation))
            .unwrap()
    }

    #[test]
    fn the_description_of_a_save_names_a_kept_adaptation_beside_every_other_part() {
        let random = Origin::Random { rule_seed: 9 };
        let named = Origin::Named {
            name: "chain".to_owned(),
        };
        for (converts, has_energy, kept) in [
            (false, false, "the adaptation"),
            (true, false, "the conversions and the adaptation"),
            (false, true, "the energy rules and the adaptation"),
            (
                true,
                true,
                "the conversions, the energy rules and the adaptation",
            ),
        ] {
            let rules = with_parts(converts, has_energy, true);
            assert_eq!(
                save_description(&random, false, 7, &rules),
                format!(
                    "Saved from the gameofme app. Started from random weights (rule seed 9) \
                     with {kept} of the rule set before them. App seed 7."
                )
            );
            assert_eq!(
                save_description(&named, true, 7, &rules),
                "Saved from the gameofme app. Started from chain, then edited by hand. App \
                 seed 7."
            );
        }
    }

    #[test]
    fn a_save_after_n_on_an_adapting_rule_set_says_the_adaptation_was_kept() {
        let rules = with_parts(false, false, true);
        let mut state = state_with(Some(rules.clone()));
        let mut controls = controls_for(&state, Vec::new());
        let host = MemoryHost::default();

        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_ne!(state.sim.rules().matrix(), rules.matrix());
        apply_action(&mut state, &mut controls, &host, Action::Save);

        let saved = host.saved();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].0, "random-8-001.toml");
        let file = gameofme_rules::parse(&saved[0].1).unwrap();
        assert_eq!(
            file.description,
            "Saved from the gameofme app. Started from random weights (rule seed 8) with the \
             adaptation of the rule set before them. App seed 7."
        );
        assert!(file.rules.adaptation().is_some());
        assert_eq!(file.rules.adaptation(), rules.adaptation());
        assert_eq!(&file.rules, state.sim.rules());
    }

    #[test]
    fn the_description_of_a_save_names_each_part_a_random_origin_kept() {
        let random = Origin::Random { rule_seed: 9 };
        let described = |converts, has_energy| {
            let rules = with_parts(converts, has_energy, false);
            save_description(&random, false, 7, &rules)
        };
        assert_eq!(
            described(false, false),
            "Saved from the gameofme app. Started from random weights (rule seed 9). App seed 7."
        );
        // Conversions alone: the text of stage 1, unchanged.
        assert_eq!(
            described(true, false),
            "Saved from the gameofme app. Started from random weights (rule seed 9) with the \
             conversions of the rule set before them. App seed 7."
        );
        assert_eq!(
            described(false, true),
            "Saved from the gameofme app. Started from random weights (rule seed 9) with the \
             energy rules of the rule set before them. App seed 7."
        );
        assert_eq!(
            described(true, true),
            "Saved from the gameofme app. Started from random weights (rule seed 9) with the \
             conversions and the energy rules of the rule set before them. App seed 7."
        );
        // A named origin's parts are its own: nothing to add, whatever it holds.
        let named = Origin::Named {
            name: "chain".to_owned(),
        };
        for (converts, has_energy) in [(false, false), (true, false), (false, true), (true, true)] {
            assert_eq!(
                save_description(&named, true, 7, &with_parts(converts, has_energy, false)),
                "Saved from the gameofme app. Started from chain, then edited by hand. App \
                 seed 7."
            );
        }
    }

    #[test]
    fn the_keys_keep_the_energy_and_the_gains_through_a_switch_a_nudge_n_and_s() {
        let host = RecordingHost::default();
        let mut app = headless(Box::new(host.clone()), None, energy_library());
        tap(&mut app, &[KeyCode::BracketRight]);
        tap(&mut app, &[KeyCode::BracketRight]);
        assert_eq!(state(&app).sim.rules(), &chain());

        tap(&mut app, &[KeyCode::Equal]);
        assert_eq!(state(&app).sim.rules().matrix()[0], 0.1);
        assert_energy_and_gains_of_the_chain(state(&app).sim.rules());
        tap(&mut app, &[KeyCode::KeyS]);
        assert_eq!(controls(&app).status, "saved recorded:chain-001");

        tap(&mut app, &[KeyCode::KeyN]);
        assert_eq!(controls(&app).status, "random weights, rule seed 8");
        assert_energy_and_gains_of_the_chain(state(&app).sim.rules());
        tap(&mut app, &[KeyCode::KeyS]);

        let received = host.received();
        assert_eq!(received.len(), 2);
        assert_eq!(received[0].base, "chain");
        assert_eq!(received[1].base, "random-8");
        for save in &received {
            assert_energy_and_gains_of_the_chain(&save.rules);
        }
        assert_eq!(&received[1].rules, state(&app).sim.rules());

        // Away from the entry, a save has neither part.
        tap(&mut app, &[KeyCode::BracketLeft]);
        tap(&mut app, &[KeyCode::KeyS]);
        let plain = &host.received()[2];
        assert_eq!(plain.base, "plain");
        assert_eq!(plain.rules.energy(), None);
        assert_eq!(plain.rules.conversions(), None);
    }
}
