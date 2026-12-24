//! The panel: a read-only text view of the rule set in force, the cursor and the status
//! line, at the top left of the window.
//!
//! [`panel_model`] is a pure function from the app's state to a list of styled spans, so
//! the text can be asserted without a window. [`PanelPlugin`] draws that model with Bevy's
//! built-in UI text and rebuilds the span entities only when the model changes. Nothing
//! here writes to the simulation or the controls.

use bevy::prelude::*;
use gameofme_sim::{Adaptation, AdaptationStatus, RuleSet};

use crate::controls::{Controls, Origin, display_name, printable_ascii};
use crate::edit::{ParamField, Target};
use crate::render::species_colour;
use crate::simulation::{SimState, SimWrites};

/// The most rows and columns of the matrix shown at once. A larger matrix shows a window
/// of this size around the cursor.
pub const MATRIX_WINDOW: usize = 8;

/// The gap between the parts of the first line.
const GAP: &str = "     ";

/// The most conversion rules listed; the rest are counted on one more line.
pub const CONVERSIONS_SHOWN: usize = 6;

/// The most colours listed in the energy block; the rest are counted on one more line.
pub const ENERGY_SHOWN: usize = 6;

/// The two lines of keys at the bottom of the panel.
pub const KEY_LINES: [&str; 2] = [
    "arrows move | Tab matrix/params | -/= change (Shift fine) | N random | [ ] library",
    "S save | Space pause | . step | R next seed | Shift+R same seed | F view | H hide",
];

/// What the panel shows: its text, cut into spans that each have one style.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PanelModel {
    pub spans: Vec<PanelSpan>,
}

/// A run of text in one style. Line breaks are part of the text.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelSpan {
    pub text: String,
    pub style: SpanStyle,
    /// Whether this is the value under the cursor.
    pub selected: bool,
}

/// How a span is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanStyle {
    Plain,
    /// Less prominent: the key lines and weights that are exactly zero.
    Dim,
    /// The colour the particles of this species are drawn in.
    Species(u8),
    /// A weight above zero.
    Positive,
    /// A weight below zero.
    Negative,
    /// A status line that reports a failure.
    Error,
}

impl PanelModel {
    /// Adds text, joining it to the span before when both look the same and neither is
    /// selected.
    fn push(&mut self, text: &str, style: SpanStyle) {
        if let Some(last) = self.spans.last_mut()
            && last.style == style
            && !last.selected
        {
            last.text.push_str(text);
            return;
        }
        self.spans.push(PanelSpan {
            text: text.to_owned(),
            style,
            selected: false,
        });
    }

    /// Adds a span of its own, selected or not. It is never joined to the span before it.
    fn push_value(&mut self, text: String, style: SpanStyle, selected: bool) {
        self.spans.push(PanelSpan {
            text,
            style,
            selected,
        });
    }
}

/// The first index of the matrix window along one axis: all of a small matrix, otherwise
/// [`MATRIX_WINDOW`] indices that hold `cursor`, kept inside the matrix.
pub fn window_start(cursor: usize, colours: usize) -> usize {
    if colours <= MATRIX_WINDOW {
        0
    } else {
        cursor
            .saturating_sub(MATRIX_WINDOW / 2 - 1)
            .min(colours - MATRIX_WINDOW)
    }
}

/// The name on the first line: `random per seed` while nothing is pinned, `random N` for
/// drawn weights, otherwise the name the host gave the rule set, as [`display_name`] shows
/// it: a file may be called anything, and the panel stays ASCII, on its lines, and short.
fn rules_name(state: &SimState, controls: &Controls) -> String {
    if state.rules.is_none() {
        return "random per seed".to_owned();
    }
    match &controls.origin {
        Origin::Random { rule_seed } => format!("random {rule_seed}"),
        Origin::Named { name } => display_name(name),
    }
}

/// The weight on `subject` from `other`, or `None` outside the matrix.
fn weight_at(rules: &RuleSet, subject: usize, other: usize) -> Option<f32> {
    let colours = rules.colours();
    (subject < colours && other < colours).then(|| rules.matrix()[subject * colours + other])
}

/// The `selected:` line: what the cursor is on, in words, and its exact value.
fn selected_line(rules: &RuleSet, cursor: Target) -> String {
    match cursor {
        Target::Weight { subject, other } => {
            let what = format!("force on colour {subject} from colour {other}");
            match weight_at(rules, subject, other) {
                Some(value) => format!("selected: {what} = {value:?}"),
                None => format!("selected: {what} is outside the matrix"),
            }
        }
        Target::Param(field) => {
            let value = field.get(rules.params());
            format!("selected: {} = {value:?}", field.name())
        }
    }
}

/// The style of the status line: [`SpanStyle::Error`] for a line that reports a failure.
fn status_style(status: &str) -> SpanStyle {
    if status.starts_with("error:") || status.starts_with("save failed:") {
        SpanStyle::Error
    } else {
        SpanStyle::Plain
    }
}

/// The live line of the adaptation block: the last reading and the bias in force, both to two
/// decimals, and `at limit` when the bias can go no further.
///
/// A `bias_limit` of 0 means the controller only measures. Its bias is then always at the
/// limit, which says nothing about the target being out of reach, so it is not marked.
fn adaptation_line(adaptation: &Adaptation, status: AdaptationStatus) -> String {
    let reading = match status.reading {
        Some(reading) => format!("now {reading:.2}"),
        None => "no reading yet".to_owned(),
    };
    let mut bias = format!("{:+.2}", status.bias);
    // A bias that rounds to zero has no sign worth showing, and -0.0 is a possible value.
    if bias == "-0.00" {
        bias = "+0.00".to_owned();
    }
    let limit = adaptation.bias_limit;
    let mark = if limit > 0.0 && status.bias.abs() >= limit {
        "  at limit"
    } else {
        ""
    };
    format!("{reading}   bias {bias}{mark}")
}

/// Builds what the panel shows from the app's state. Pure: the same state and controls give
/// the same model.
///
/// The step count is part of the model only while paused, so a running simulation leaves
/// the model unchanged from frame to frame. The one exception is the live line of a rule set
/// with an adaptation, below: it changes when a reading does, so at most once every
/// [`Adaptation::every`] steps.
///
/// A rule set with conversions has a read-only block after the parameters: the contact
/// radius, then at most [`CONVERSIONS_SHOWN`] rules as `by + from -> to   p probability` in
/// file order, with the three colours in their species colours. It shows the rules, never
/// the particles' colours, so it too stays the same while the simulation runs. Without
/// conversions nothing is added.
///
/// A rule set with energy rules has a second read-only block after that one: a line
/// `energy`, then at most [`ENERGY_SHOWN`] colours that have a positive drain, in colour
/// order, as `colour  start initial  drain drain  -> starve_to` with the two colours in
/// their species colours. A colour with no drain never starves and is not listed. With
/// energy rules every conversion line also ends in `  gain <value>`, zero included. The
/// block shows the table, never the particles' energies. Without energy rules nothing is
/// added and the conversion lines are as they are without them.
///
/// A rule set with an adaptation has a third read-only block, of two lines: the band to hold,
/// and what the controller last measured and did ([`adaptation_line`]). The matrix above
/// stays the authored one, without the bias. Without an adaptation nothing is added.
pub fn panel_model(state: &SimState, controls: &Controls) -> PanelModel {
    use SpanStyle::{Dim, Negative, Plain, Positive, Species};

    let rules = state.sim.rules();
    let colours = rules.colours();
    let mut model = PanelModel::default();

    // First line.
    let mut first = format!("rules: {}", rules_name(state, controls));
    if controls.edited {
        first.push_str(" (edited)");
    }
    first.push_str(&format!("{GAP}seed {}", state.seed));
    if state.paused {
        first.push_str(&format!("{GAP}PAUSED at step {}", state.sim.step_count()));
    }
    first.push('\n');
    model.push(&first, Plain);

    // The matrix: a window around the cursor's cell, or around the cell `Tab` returns to
    // while the cursor is on a parameter.
    let selected_cell = match controls.cursor {
        Target::Weight { subject, other } => Some((subject, other)),
        Target::Param(_) => None,
    };
    let (focus_row, focus_column) = selected_cell.unwrap_or(match controls.parked {
        Target::Weight { subject, other } => (subject, other),
        Target::Param(_) => (0, 0),
    });
    let shown = colours.min(MATRIX_WINDOW);
    let rows = window_start(focus_row, colours);
    let columns = window_start(focus_column, colours);
    let label_width = if colours > 100 { 3 } else { 2 };

    // Column headers: each number ends above the fourth character of its column's weights.
    model.push("   ", Plain);
    for other in columns..columns + shown {
        let number = other.to_string();
        model.push(&" ".repeat(6usize.saturating_sub(number.len())), Plain);
        model.push_value(number, Species(other as u8), false);
        model.push(" ", Plain);
    }
    // Drop the space after the last header so no line ends in white space.
    if let Some(last) = model.spans.last_mut()
        && last.style == Plain
        && last.text == " "
    {
        model.spans.pop();
    }
    model.push("\n", Plain);

    for subject in rows..rows + shown {
        model.push_value(
            format!("{subject:>label_width$}"),
            Species(subject as u8),
            false,
        );
        model.push(&" ".repeat(3 - label_width), Plain);
        for other in columns..columns + shown {
            let weight = weight_at(rules, subject, other).unwrap_or(0.0);
            let style = if weight > 0.0 {
                Positive
            } else if weight < 0.0 {
                Negative
            } else {
                Dim
            };
            model.push("  ", Plain);
            model.push_value(
                format!("{weight:+.2}"),
                style,
                selected_cell == Some((subject, other)),
            );
        }
        model.push("\n", Plain);
    }

    model.push(&selected_line(rules, controls.cursor), Plain);
    model.push("\n", Plain);

    // The parameters: one span each, so the highlight covers the name and the value.
    for field in ParamField::ALL {
        model.push("   ", Plain);
        let value = field.get(rules.params());
        model.push_value(
            format!("{:<17}{value}", field.name()),
            Plain,
            controls.cursor == Target::Param(field),
        );
        model.push("\n", Plain);
    }

    // The conversions, read-only: no cursor reaches them.
    if let Some(conversions) = rules.conversions() {
        model.push(
            &format!("conversion  radius {}\n", conversions.radius()),
            Plain,
        );
        let listed = conversions.rules();
        for rule in listed.iter().take(CONVERSIONS_SHOWN) {
            // A rule's colours are below the colour count, which is at most 256.
            let species = |colour: usize| Species(colour as u8);
            model.push("   ", Plain);
            model.push_value(rule.by.to_string(), species(rule.by), false);
            model.push(" + ", Plain);
            model.push_value(rule.from.to_string(), species(rule.from), false);
            model.push(" -> ", Plain);
            model.push_value(rule.to.to_string(), species(rule.to), false);
            model.push(&format!("   p {}", rule.probability), Plain);
            // A gain means something only with energy rules; without them it is zero.
            if rules.energy().is_some() {
                model.push(&format!("  gain {}", rule.gain), Plain);
            }
            model.push("\n", Plain);
        }
        if listed.len() > CONVERSIONS_SHOWN {
            let more = listed.len() - CONVERSIONS_SHOWN;
            model.push(&format!("   + {more} more\n"), Plain);
        }
    }

    // The energy rules, read-only too: the colours that can starve.
    if let Some(energy) = rules.energy() {
        model.push("energy\n", Plain);
        // A colour and its `starve_to` are below the colour count, which is at most 256.
        let species = |colour: usize| Species(colour as u8);
        let draining = || (0..energy.drain().len()).filter(|&colour| energy.drain()[colour] > 0.0);
        for colour in draining().take(ENERGY_SHOWN) {
            let to = energy.starve_to()[colour];
            model.push("   ", Plain);
            model.push_value(colour.to_string(), species(colour), false);
            model.push(
                &format!(
                    "  start {}  drain {}  -> ",
                    energy.initial()[colour],
                    energy.drain()[colour]
                ),
                Plain,
            );
            model.push_value(to.to_string(), species(to), false);
            model.push("\n", Plain);
        }
        let more = draining().count().saturating_sub(ENERGY_SHOWN);
        if more > 0 {
            model.push(&format!("   + {more} more\n"), Plain);
        }
    }

    // The adaptation, read-only too: the band, then the controller's state.
    if let (Some(adaptation), Some(status)) = (rules.adaptation(), state.sim.adaptation()) {
        model.push(
            &format!(
                "adaptation  clustered {} to {}\n   {}\n",
                adaptation.low,
                adaptation.high,
                adaptation_line(adaptation, status)
            ),
            Plain,
        );
    }

    // The status line, a span of its own even when empty styles match.
    // It can carry text the app did not choose (a save directory in a label, an error from
    // the system), so it is shown as printable ASCII on one line like the name.
    let status = status_style(&controls.status);
    let shown = printable_ascii(&controls.status);
    if status == Plain {
        model.push(&shown, Plain);
        model.push("\n", Plain);
    } else {
        model.push_value(shown, status, false);
        model.push("\n", Plain);
    }

    model.push(&KEY_LINES.join("\n"), Dim);
    model
}

/// Font size of the panel's text, in logical pixels.
pub const PANEL_FONT_SIZE: f32 = 14.0;

/// The text colour of a span. `colours` is the species count, for the headers.
pub fn span_colour(span: &PanelSpan, colours: usize) -> Color {
    if span.selected {
        return Color::BLACK;
    }
    match span.style {
        SpanStyle::Plain => Color::srgb(0.9, 0.9, 0.9),
        SpanStyle::Dim => Color::srgb(0.6, 0.6, 0.6),
        SpanStyle::Species(colour) => {
            let [r, g, b, a] = species_colour(colour, colours);
            Color::linear_rgba(r, g, b, a)
        }
        SpanStyle::Positive => Color::srgb(0.4, 0.9, 0.4),
        SpanStyle::Negative => Color::srgb(1.0, 0.45, 0.45),
        SpanStyle::Error => Color::srgb(1.0, 0.65, 0.2),
    }
}

/// The background drawn behind the selected span.
pub const SELECTED_BACKGROUND: Color = Color::srgb(0.95, 0.95, 0.95);

/// Marks the one UI entity that holds the panel's text.
#[derive(Component)]
pub struct PanelRoot;

/// Spawns the panel and keeps it in step with the app's state.
pub struct PanelPlugin;

impl Plugin for PanelPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_panel)
            // After the writes, so the frame that handles a key already shows its effect.
            .add_systems(Update, update_panel.after(SimWrites));
    }
}

fn spawn_panel(mut commands: Commands) {
    commands.spawn((
        PanelRoot,
        // The root's own text is empty: everything shown is in its `TextSpan` children.
        Text::default(),
        TextFont::from_font_size(PANEL_FONT_SIZE),
        // Never wrap: a wrapped line would break the columns.
        TextLayout::new(Justify::Left, LineBreak::NoWrap),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(8.0),
            top: Val::Px(8.0),
            padding: UiRect::all(Val::Px(6.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.7)),
    ));
}

/// Builds the model, and only when it differs from the one on screen replaces the span
/// entities. Sets the root's visibility from [`Controls::panel_visible`].
fn update_panel(
    mut commands: Commands,
    state: Res<SimState>,
    controls: Res<Controls>,
    root: Single<(Entity, &mut Visibility), With<PanelRoot>>,
    mut shown: Local<PanelModel>,
) {
    let (root, mut visibility) = root.into_inner();
    let wanted = if controls.panel_visible {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    if *visibility != wanted {
        *visibility = wanted;
    }

    let model = panel_model(&state, &controls);
    if model == *shown {
        return;
    }
    let colours = state.sim.rules().colours();
    commands
        .entity(root)
        .despawn_children()
        .with_children(|parent| {
            for span in &model.spans {
                let mut child = parent.spawn((
                    TextSpan::new(span.text.clone()),
                    TextFont::from_font_size(PANEL_FONT_SIZE),
                    TextColor(span_colour(span, colours)),
                ));
                if span.selected {
                    child.insert(TextBackgroundColor(SELECTED_BACKGROUND));
                }
            }
        });
    *shown = model;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use gameofme_sim::{Conversion, ConversionSet, EnergySet, Params};

    use super::*;
    use crate::controls::{Action, ControlsPlugin, LibraryEntry, apply_action};
    use crate::edit::{Direction, Step};
    use crate::host::{HostRes, MemoryHost};
    use crate::simulation::{SimConfig, SimPlugin, build_simulation, build_simulation_with_rules};

    const SEED: u64 = 7;

    /// The whole text of a model, without styles.
    trait ModelText {
        fn text(&self) -> String;
    }

    impl ModelText for PanelModel {
        fn text(&self) -> String {
            self.spans.iter().map(|span| span.text.as_str()).collect()
        }
    }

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

    /// `colours` colours with weights that differ from cell to cell: cell `i` holds
    /// `(i % 21 - 10) / 10`.
    fn varied(colours: usize) -> RuleSet {
        let matrix = (0..colours * colours)
            .map(|i| ((i % 21) as f32 - 10.0) / 10.0)
            .collect();
        RuleSet::new(colours, matrix, Params::default()).unwrap()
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
    fn controls_for(state: &SimState) -> Controls {
        let named = state.rules.as_ref().map(|_| "start".to_owned());
        Controls::new(state.seed, named, Vec::new(), "library: test".to_owned())
    }

    fn weight(subject: usize, other: usize) -> Target {
        Target::Weight { subject, other }
    }

    fn selected(model: &PanelModel) -> Vec<&PanelSpan> {
        model.spans.iter().filter(|span| span.selected).collect()
    }

    /// The spans that show a weight: a sign, a digit, a point and two digits.
    fn weight_spans(model: &PanelModel) -> Vec<&PanelSpan> {
        model
            .spans
            .iter()
            .filter(|span| {
                let text = span.text.as_bytes();
                text.len() == 5
                    && (text[0] == b'+' || text[0] == b'-')
                    && text[1].is_ascii_digit()
                    && text[2] == b'.'
                    && text[3].is_ascii_digit()
                    && text[4].is_ascii_digit()
            })
            .collect()
    }

    /// The species spans in order: the column headers, then the row labels.
    fn species_spans(model: &PanelModel) -> Vec<(String, u8)> {
        model
            .spans
            .iter()
            .filter_map(|span| match span.style {
                SpanStyle::Species(colour) => Some((span.text.trim().to_owned(), colour)),
                _ => None,
            })
            .collect()
    }

    // --- the model ---

    #[test]
    fn the_model_for_three_colours_is_this_exact_text() {
        let state = state_with(Some(three_colours()));
        let controls = controls_for(&state);
        let model = panel_model(&state, &controls);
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
library: test
arrows move | Tab matrix/params | -/= change (Shift fine) | N random | [ ] library
S save | Space pause | . step | R next seed | Shift+R same seed | F view | H hide";
        assert_eq!(model.text(), expected);
        assert!(model.text().is_ascii());
        assert!(model.text().lines().all(|line| line == line.trim_end()));
        // No span is empty: an empty span would be an entity that draws nothing.
        assert!(model.spans.iter().all(|span| !span.text.is_empty()));
    }

    #[test]
    fn the_spans_carry_the_styles() {
        let state = state_with(Some(three_colours()));
        let controls = controls_for(&state);
        let model = panel_model(&state, &controls);

        // Headers first, then row labels, each in its own species colour.
        let species = species_spans(&model);
        let expected: Vec<(String, u8)> = [0u8, 1, 2, 0, 1, 2]
            .iter()
            .map(|&colour| (colour.to_string(), colour))
            .collect();
        assert_eq!(species, expected);

        let weights = weight_spans(&model);
        assert_eq!(weights.len(), 9);
        for span in &weights {
            let expected = if span.text.starts_with('+') {
                SpanStyle::Positive
            } else {
                SpanStyle::Negative
            };
            assert_eq!(span.style, expected, "{span:?}");
        }
        let texts: Vec<&str> = weights.iter().map(|span| span.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "+0.40", "+0.70", "-0.50", "-0.50", "+0.40", "+0.70", "+0.70", "-0.50", "+0.40"
            ]
        );

        let last = model.spans.last().unwrap();
        assert_eq!(last.style, SpanStyle::Dim);
        assert_eq!(last.text, KEY_LINES.join("\n"));
    }

    #[test]
    fn a_zero_weight_is_dim_and_keeps_its_sign_column() {
        let rules = RuleSet::new(2, vec![0.0, 1.0, -1.0, -0.0], Params::default()).unwrap();
        let state = state_with(Some(rules));
        let model = panel_model(&state, &controls_for(&state));
        let weights = weight_spans(&model);
        let seen: Vec<(&str, SpanStyle)> = weights
            .iter()
            .map(|span| (span.text.as_str(), span.style))
            .collect();
        assert_eq!(
            seen,
            [
                ("+0.00", SpanStyle::Dim),
                ("+1.00", SpanStyle::Positive),
                ("-1.00", SpanStyle::Negative),
                ("-0.00", SpanStyle::Dim),
            ]
        );
    }

    #[test]
    fn the_selected_span_follows_the_cursor_and_is_the_only_one() {
        let state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state);
        let matrix = state.sim.rules().matrix().to_vec();

        for subject in 0..3 {
            for other in 0..3 {
                controls.cursor = weight(subject, other);
                let model = panel_model(&state, &controls);
                let chosen = selected(&model);
                assert_eq!(chosen.len(), 1, "{subject} {other}");
                // The selected span is the weight span at that row and column.
                let weights = weight_spans(&model);
                assert!(std::ptr::eq(chosen[0], weights[subject * 3 + other]));
                let value = matrix[subject * 3 + other];
                assert_eq!(chosen[0].text, format!("{value:+.2}"));
                let line = format!(
                    "selected: force on colour {subject} from colour {other} = {value:?}\n"
                );
                assert!(model.text().contains(&line), "{}", model.text());
            }
        }

        let expected = [
            (ParamField::RRepel, "r_repel          25", "r_repel = 25.0"),
            (ParamField::RPeak, "r_peak           50", "r_peak = 50.0"),
            (
                ParamField::RAttract,
                "r_attract        75",
                "r_attract = 75.0",
            ),
            (
                ParamField::ForceStrength,
                "force_strength   100",
                "force_strength = 100.0",
            ),
            (ParamField::Friction, "friction         2", "friction = 2.0"),
            (
                ParamField::MaxSpeed,
                "max_speed        200",
                "max_speed = 200.0",
            ),
        ];
        for (field, span, line) in expected {
            controls.cursor = Target::Param(field);
            let model = panel_model(&state, &controls);
            let chosen = selected(&model);
            assert_eq!(chosen.len(), 1, "{field:?}");
            assert_eq!(chosen[0].text, span);
            assert_eq!(chosen[0].style, SpanStyle::Plain);
            assert!(
                model.text().contains(&format!("selected: {line}\n")),
                "{}",
                model.text()
            );
        }
    }

    #[test]
    fn moving_the_cursor_through_actions_moves_the_selected_span() {
        let host = MemoryHost::default();
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state);
        apply_action(
            &mut state,
            &mut controls,
            &host,
            Action::MoveCursor { dx: 1, dy: 2 },
        );
        let model = panel_model(&state, &controls);
        // Row 2, column 1 of the three-colour matrix is -0.5.
        assert_eq!(selected(&model).len(), 1);
        assert_eq!(selected(&model)[0].text, "-0.50");
        assert!(
            model
                .text()
                .contains("selected: force on colour 2 from colour 1 = -0.5\n")
        );

        apply_action(&mut state, &mut controls, &host, Action::ToggleFocus);
        let model = panel_model(&state, &controls);
        assert_eq!(selected(&model).len(), 1);
        assert_eq!(selected(&model)[0].text, "r_repel          25");
    }

    #[test]
    fn a_cursor_outside_the_matrix_selects_nothing_and_says_so() {
        let state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state);
        controls.cursor = weight(5, 1);
        let model = panel_model(&state, &controls);
        assert!(selected(&model).is_empty());
        assert!(
            model
                .text()
                .contains("selected: force on colour 5 from colour 1 is outside the matrix\n")
        );
    }

    #[test]
    fn six_colours_show_the_whole_matrix() {
        let state = state_with(Some(varied(6)));
        let model = panel_model(&state, &controls_for(&state));
        assert_eq!(weight_spans(&model).len(), 36);
        let text = model.text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 18);
        assert_eq!(lines[1], "        0      1      2      3      4      5");
        // Cells 0 to 5 of the varied matrix, then cells 30 to 35 (30 % 21 is 9).
        assert_eq!(lines[2], " 0   -1.00  -0.90  -0.80  -0.70  -0.60  -0.50");
        assert_eq!(lines[7], " 5   -0.10  +0.00  +0.10  +0.20  +0.30  +0.40");
    }

    #[test]
    fn eight_and_nine_colours_sit_on_either_side_of_the_window() {
        let state = state_with(Some(varied(8)));
        let mut controls = controls_for(&state);
        controls.cursor = weight(7, 7);
        let model = panel_model(&state, &controls);
        assert_eq!(weight_spans(&model).len(), 64);
        assert_eq!(species_spans(&model)[0].1, 0);

        let state = state_with(Some(varied(9)));
        let mut controls = controls_for(&state);
        controls.cursor = weight(8, 0);
        let model = panel_model(&state, &controls);
        assert_eq!(weight_spans(&model).len(), 64);
        let species = species_spans(&model);
        // Columns 0 to 7, rows 1 to 8.
        assert_eq!(species[0].1, 0);
        assert_eq!(species[7].1, 7);
        assert_eq!(species[8].1, 1);
        assert_eq!(species[15].1, 8);
        assert_eq!(selected(&model).len(), 1);
    }

    #[test]
    fn window_start_keeps_the_cursor_inside_and_the_window_inside_the_matrix() {
        for colours in [1, 2, 6, 8] {
            for cursor in 0..colours {
                assert_eq!(window_start(cursor, colours), 0);
            }
        }
        for colours in [9, 10, 100, 256] {
            for cursor in 0..colours {
                let start = window_start(cursor, colours);
                assert!(start <= cursor && cursor < start + MATRIX_WINDOW);
                assert!(start + MATRIX_WINDOW <= colours);
            }
        }
        assert_eq!(window_start(0, 256), 0);
        assert_eq!(window_start(3, 256), 0);
        assert_eq!(window_start(4, 256), 1);
        assert_eq!(window_start(200, 256), 197);
        assert_eq!(window_start(255, 256), 248);
    }

    #[test]
    fn two_hundred_and_fifty_six_colours_show_a_window_with_the_real_indices() {
        let state = state_with(Some(varied(256)));
        let matrix = state.sim.rules().matrix().to_vec();
        let mut controls = controls_for(&state);
        controls.cursor = weight(200, 131);
        let model = panel_model(&state, &controls);

        assert_eq!(weight_spans(&model).len(), 64);
        assert!(model.spans.len() < 200, "{}", model.spans.len());
        let species = species_spans(&model);
        let expected: Vec<(String, u8)> = (128u8..136)
            .chain(197u8..205)
            .map(|colour| (colour.to_string(), colour))
            .collect();
        assert_eq!(species, expected);

        let chosen = selected(&model);
        assert_eq!(chosen.len(), 1);
        let value = matrix[200 * 256 + 131];
        assert_eq!(chosen[0].text, format!("{value:+.2}"));
        // Row 200 is the fourth row of the window, column 131 the fourth column.
        assert!(std::ptr::eq(chosen[0], weight_spans(&model)[3 * 8 + 3]));

        let text = model.text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 20);
        assert_eq!(
            lines[1],
            "      128    129    130    131    132    133    134    135"
        );
        let row: Vec<String> = (128..136)
            .map(|other| format!("{:+.2}", matrix[200 * 256 + other]))
            .collect();
        assert_eq!(lines[5], format!("200  {}", row.join("  ")));
        assert!(text.contains(&format!(
            "selected: force on colour 200 from colour 131 = {value:?}\n"
        )));

        // The far corner and the near corner stay inside the matrix.
        controls.cursor = weight(255, 255);
        let model = panel_model(&state, &controls);
        assert_eq!(weight_spans(&model).len(), 64);
        let species = species_spans(&model);
        assert_eq!(species[0], ("248".to_owned(), 248));
        assert_eq!(species[15], ("255".to_owned(), 255));
        assert_eq!(selected(&model).len(), 1);
        assert!(std::ptr::eq(selected(&model)[0], weight_spans(&model)[63]));

        controls.cursor = weight(0, 0);
        let model = panel_model(&state, &controls);
        let species = species_spans(&model);
        assert_eq!(species[0], ("0".to_owned(), 0));
        assert_eq!(species[15], ("7".to_owned(), 7));
        assert!(std::ptr::eq(selected(&model)[0], weight_spans(&model)[0]));
    }

    #[test]
    fn on_a_parameter_the_matrix_window_stays_where_tab_returns_to() {
        let host = MemoryHost::default();
        let mut state = state_with(Some(varied(256)));
        let mut controls = controls_for(&state);
        controls.cursor = weight(200, 131);
        let before = species_spans(&panel_model(&state, &controls));
        apply_action(&mut state, &mut controls, &host, Action::ToggleFocus);
        let model = panel_model(&state, &controls);
        assert_eq!(species_spans(&model), before);
        assert_eq!(weight_spans(&model).len(), 64);
        assert_eq!(selected(&model).len(), 1);
        assert_eq!(selected(&model)[0].text, "r_repel          25");
    }

    #[test]
    fn paused_at_step_n_appears_only_while_paused() {
        let mut state = state_with(Some(three_colours()));
        let controls = controls_for(&state);
        let first_line = |state: &SimState| {
            let text = panel_model(state, &controls).text();
            text.lines().next().unwrap().to_owned()
        };

        assert_eq!(first_line(&state), "rules: start     seed 7");
        // Running: stepping does not change the model.
        let running = panel_model(&state, &controls);
        for _ in 0..12 {
            state.sim.step();
        }
        assert_eq!(panel_model(&state, &controls), running);
        assert!(!panel_model(&state, &controls).text().contains("PAUSED"));

        state.paused = true;
        assert_eq!(
            first_line(&state),
            "rules: start     seed 7     PAUSED at step 12"
        );
        state.sim.step();
        assert_eq!(
            first_line(&state),
            "rules: start     seed 7     PAUSED at step 13"
        );

        state.paused = false;
        assert_eq!(first_line(&state), "rules: start     seed 7");
    }

    #[test]
    fn edited_appears_after_a_nudge_and_the_name_follows_the_origin() {
        let host = MemoryHost::default();
        let mut state = state_with(None);
        let mut controls = controls_for(&state);
        let first_line = |state: &SimState, controls: &Controls| {
            let text = panel_model(state, controls).text();
            text.lines().next().unwrap().to_owned()
        };

        assert_eq!(
            first_line(&state, &controls),
            "rules: random per seed     seed 7"
        );
        assert!(!panel_model(&state, &controls).text().contains("(edited)"));

        // A fine nudge always has room to move one way or the other.
        let before = state.sim.rules().clone();
        apply_action(
            &mut state,
            &mut controls,
            &host,
            Action::Nudge(Direction::Up, Step::Fine),
        );
        if state.sim.rules() == &before {
            apply_action(
                &mut state,
                &mut controls,
                &host,
                Action::Nudge(Direction::Down, Step::Fine),
            );
        }
        assert_ne!(state.sim.rules(), &before);
        assert_eq!(
            first_line(&state, &controls),
            "rules: random 7 (edited)     seed 7"
        );
        // The status line shows what the nudge did.
        let text = panel_model(&state, &controls).text();
        assert!(text.contains(&format!("\n{}\n", controls.status)), "{text}");
        assert!(
            controls
                .status
                .starts_with("force on colour 0 from colour 0 = ")
        );

        // Randomise needs two presses over unsaved edits; then the edit mark goes.
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        apply_action(&mut state, &mut controls, &host, Action::Randomise);
        assert_eq!(first_line(&state, &controls), "rules: random 8     seed 7");

        // A named rule set, edited and paused: all three marks on one line.
        let mut state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state);
        apply_action(
            &mut state,
            &mut controls,
            &host,
            Action::Nudge(Direction::Up, Step::Coarse),
        );
        state.paused = true;
        assert_eq!(
            first_line(&state, &controls),
            "rules: start (edited)     seed 7     PAUSED at step 0"
        );
    }

    #[test]
    fn an_oddly_named_rule_set_is_shown_in_ascii_on_one_line_and_cut_short() {
        let state = state_with(Some(three_colours()));
        let plain = panel_model(&state, &controls_for(&state)).text();
        let first_line = |name: &str| {
            let controls = Controls::new(7, Some(name.to_owned()), Vec::new(), String::new());
            let text = panel_model(&state, &controls).text();
            assert!(text.is_ascii(), "{name:?}");
            assert!(!text.contains('\t'), "{name:?}");
            assert_eq!(text.lines().count(), plain.lines().count(), "{name:?}");
            // The origin keeps the real name: only the display changes.
            assert_eq!(
                controls.origin,
                Origin::Named {
                    name: name.to_owned()
                }
            );
            text.lines().next().unwrap().to_owned()
        };
        assert_eq!(first_line("caf\u{e9}"), "rules: caf?     seed 7");
        assert_eq!(first_line("\u{89c4}\u{5219}"), "rules: ??     seed 7");
        assert_eq!(first_line("two\nlines"), "rules: two?lines     seed 7");
        assert_eq!(first_line("tab\there"), "rules: tab?here     seed 7");
        assert_eq!(
            first_line(&"x".repeat(250)),
            format!("rules: {}...     seed 7", "x".repeat(37))
        );
        assert_eq!(
            first_line(&"x".repeat(40)).len(),
            "rules:      seed 7".len() + 40
        );
        assert_eq!(first_line("flocks"), "rules: flocks     seed 7");
    }

    #[test]
    fn the_status_line_is_shown_in_ascii_on_one_line_and_not_cut() {
        let state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state);
        let plain = panel_model(&state, &controls).text();
        let long = "p".repeat(120);
        for (status, shown) in [
            (
                "saved /home/zo\u{eb}/saved-rules/caf--001.toml".to_owned(),
                "saved /home/zo?/saved-rules/caf--001.toml".to_owned(),
            ),
            (
                "save failed: no\nsuch\tdirectory \u{89c4}".to_owned(),
                "save failed: no?such?directory ?".to_owned(),
            ),
            (format!("saved {long}"), format!("saved {long}")),
        ] {
            controls.status = status.clone();
            let model = panel_model(&state, &controls);
            let text = model.text();
            assert!(text.is_ascii(), "{status:?}");
            assert_eq!(text.lines().count(), plain.lines().count(), "{status:?}");
            assert!(text.contains(&format!("\n{shown}\n")), "{status:?}: {text}");
            let style = status_style(&status);
            assert!(
                model
                    .spans
                    .iter()
                    .any(|span| span.text.contains(&shown) && span.style == style),
                "{status:?}"
            );
            assert_eq!(controls.status, status, "the controls keep the real text");
        }
    }

    #[test]
    fn a_failure_on_the_status_line_has_the_error_style() {
        let state = state_with(Some(three_colours()));
        let mut controls = controls_for(&state);
        let status_span = |controls: &Controls| {
            let model = panel_model(&state, controls);
            model
                .spans
                .iter()
                .find(|span| span.text.contains(&controls.status))
                .unwrap()
                .clone()
        };

        assert_eq!(status_span(&controls).style, SpanStyle::Plain);
        for failure in ["save failed: no room", "error: bad start-up"] {
            controls.status = failure.to_owned();
            let span = status_span(&controls);
            assert_eq!(span.text, failure);
            assert_eq!(span.style, SpanStyle::Error);
            assert!(!span.selected);
        }
        // An empty status keeps its line and adds no empty span.
        controls.status.clear();
        let model = panel_model(&state, &controls);
        assert!(model.spans.iter().all(|span| !span.text.is_empty()));
        assert_eq!(model.text().lines().count(), 15);
    }

    #[test]
    fn the_model_is_a_pure_function_of_its_arguments() {
        let state = state_with(None);
        let controls = controls_for(&state);
        assert_eq!(
            panel_model(&state, &controls),
            panel_model(&state, &controls)
        );
    }

    // --- conversions ---

    /// [`three_colours`] with a cycle of conversions: each colour converts the next.
    fn cycle() -> RuleSet {
        let rule = |by, from, to| Conversion {
            by,
            from,
            to,
            probability: 0.2,
            gain: 0.0,
        };
        let conversions =
            ConversionSet::new(20.0, vec![rule(0, 1, 0), rule(1, 2, 1), rule(2, 0, 2)]).unwrap();
        three_colours().with_conversions(Some(conversions)).unwrap()
    }

    /// Four colours and `count` rules (at most 12), each with its own `(by, from)` pair.
    fn many_conversions(count: usize) -> RuleSet {
        let rules: Vec<Conversion> = (0..4)
            .flat_map(|by| {
                (0..4)
                    .filter(move |from| *from != by)
                    .map(move |from| (by, from))
            })
            .take(count)
            .map(|(by, from)| Conversion {
                by,
                from,
                to: by,
                probability: 0.125,
                gain: 0.0,
            })
            .collect();
        assert_eq!(rules.len(), count);
        varied(4)
            .with_conversions(Some(ConversionSet::new(7.5, rules).unwrap()))
            .unwrap()
    }

    #[test]
    fn the_model_with_conversions_is_this_exact_text() {
        let state = state_with(Some(cycle()));
        let controls = controls_for(&state);
        let model = panel_model(&state, &controls);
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
conversion  radius 20
   0 + 1 -> 0   p 0.2
   1 + 2 -> 1   p 0.2
   2 + 0 -> 2   p 0.2
library: test
arrows move | Tab matrix/params | -/= change (Shift fine) | N random | [ ] library
S save | Space pause | . step | R next seed | Shift+R same seed | F view | H hide";
        assert_eq!(model.text(), expected);
        assert!(model.text().is_ascii());
        assert!(model.text().lines().all(|line| line == line.trim_end()));
        assert!(model.spans.iter().all(|span| !span.text.is_empty()));
    }

    #[test]
    fn without_conversions_the_model_is_the_model_of_the_same_rules_stripped_of_the_block() {
        // The block is the only difference conversions make to the model.
        let converting = state_with(Some(cycle()));
        let plain = state_with(Some(three_colours()));
        let with = panel_model(&converting, &controls_for(&converting));
        let without = panel_model(&plain, &controls_for(&plain));
        assert!(!without.text().contains("conversion"));
        assert!(!without.text().contains("->"));
        let block = "conversion  radius 20\n   0 + 1 -> 0   p 0.2\n   1 + 2 -> 1   p 0.2\n   \
                     2 + 0 -> 2   p 0.2\n";
        assert_eq!(with.text().replace(block, ""), without.text());
    }

    #[test]
    fn the_colours_of_a_conversion_are_species_spans_and_nothing_in_the_block_is_selected() {
        let state = state_with(Some(cycle()));
        let mut controls = controls_for(&state);
        let model = panel_model(&state, &controls);
        // Headers, row labels, then `by`, `from`, `to` of each rule in file order.
        let expected: Vec<(String, u8)> = [0u8, 1, 2, 0, 1, 2, 0, 1, 0, 1, 2, 1, 2, 0, 2]
            .iter()
            .map(|&colour| (colour.to_string(), colour))
            .collect();
        assert_eq!(species_spans(&model), expected);
        // The colour numbers of the block are spans of their own, exactly the number.
        let block_start = model
            .spans
            .iter()
            .position(|span| span.text.contains("conversion  radius 20"))
            .unwrap();
        let block: Vec<&PanelSpan> = model.spans[block_start..]
            .iter()
            .filter(|span| matches!(span.style, SpanStyle::Species(_)))
            .collect();
        assert_eq!(block.len(), 9);
        for span in block {
            let SpanStyle::Species(colour) = span.style else {
                unreachable!()
            };
            assert_eq!(span.text, colour.to_string());
            assert!(!span.selected);
        }

        // Wherever the cursor is, exactly one span is selected and it is not in the block.
        let mut targets: Vec<Target> = ParamField::ALL.into_iter().map(Target::Param).collect();
        targets.push(weight(2, 2));
        for target in targets {
            controls.cursor = target;
            let model = panel_model(&state, &controls);
            let chosen = selected(&model);
            assert_eq!(chosen.len(), 1, "{target:?}");
            assert!(!chosen[0].text.contains("->"));
            assert!(model.text().contains("   2 + 0 -> 2   p 0.2\n"));
        }
    }

    #[test]
    fn the_radius_and_the_probability_print_as_short_decimals() {
        for (radius, probability, header, tail) in [
            (20.0_f32, 0.2_f32, "conversion  radius 20\n", "p 0.2\n"),
            (7.5, 1.0, "conversion  radius 7.5\n", "p 1\n"),
            (0.0, 0.0, "conversion  radius 0\n", "p 0\n"),
            (0.1, 0.05, "conversion  radius 0.1\n", "p 0.05\n"),
        ] {
            let rule = Conversion {
                by: 0,
                from: 1,
                to: 2,
                probability,
                gain: 0.0,
            };
            let rules = three_colours()
                .with_conversions(Some(ConversionSet::new(radius, vec![rule]).unwrap()))
                .unwrap();
            let state = state_with(Some(rules));
            let text = panel_model(&state, &controls_for(&state)).text();
            assert!(text.contains(header), "{text}");
            assert!(text.contains(&format!("   0 + 1 -> 2   {tail}")), "{text}");
        }
    }

    #[test]
    fn at_most_six_conversions_are_listed_and_the_rest_are_counted() {
        let lines_of = |count: usize| -> Vec<String> {
            let state = state_with(Some(many_conversions(count)));
            let text = panel_model(&state, &controls_for(&state)).text();
            assert!(text.lines().all(|line| line == line.trim_end()));
            text.lines()
                .skip_while(|line| !line.starts_with("conversion"))
                .take_while(|line| *line != "library: test")
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(CONVERSIONS_SHOWN, 6);
        // Up to six: every rule, and no count.
        for count in [1, 5, 6] {
            let lines = lines_of(count);
            assert_eq!(lines.len(), 1 + count, "{lines:?}");
            assert_eq!(lines[0], "conversion  radius 7.5");
            assert!(lines.iter().all(|line| !line.contains("more")));
        }
        assert_eq!(
            lines_of(7),
            [
                "conversion  radius 7.5",
                "   0 + 1 -> 0   p 0.125",
                "   0 + 2 -> 0   p 0.125",
                "   0 + 3 -> 0   p 0.125",
                "   1 + 0 -> 1   p 0.125",
                "   1 + 2 -> 1   p 0.125",
                "   1 + 3 -> 1   p 0.125",
                "   + 1 more",
            ]
        );
        let twelve = lines_of(12);
        assert_eq!(twelve.len(), 8);
        assert_eq!(twelve[6], "   1 + 3 -> 1   p 0.125");
        assert_eq!(twelve[7], "   + 6 more");
    }

    #[test]
    fn a_running_simulation_that_converts_leaves_the_model_unchanged() {
        // Dense and certain, so colours change in the first steps.
        let rule = |by, from, to| Conversion {
            by,
            from,
            to,
            probability: 1.0,
            gain: 0.0,
        };
        let conversions =
            ConversionSet::new(20.0, vec![rule(0, 1, 0), rule(1, 2, 1), rule(2, 0, 2)]).unwrap();
        let rules = three_colours().with_conversions(Some(conversions)).unwrap();
        let config = SimConfig {
            world_width: 200.0,
            world_height: 200.0,
            particles: 100,
            ..SimConfig::default()
        };
        let mut state = SimState {
            sim: build_simulation_with_rules(&config, SEED, &rules).unwrap(),
            seed: SEED,
            config,
            rules: Some(rules),
            paused: false,
            generation: 0,
        };
        let controls = controls_for(&state);
        let before = panel_model(&state, &controls);
        let colours = state.sim.particles().colours().to_vec();
        for _ in 0..50 {
            state.sim.step();
            assert_eq!(panel_model(&state, &controls), before);
        }
        assert_ne!(
            state.sim.particles().colours(),
            &colours[..],
            "no particle changed colour, so the test shows nothing"
        );
    }

    #[test]
    fn span_colours_match_the_dots_and_the_highlight_is_dark_on_light() {
        let span = |style, selected| PanelSpan {
            text: "x".to_owned(),
            style,
            selected,
        };
        for colours in [3usize, 6, 256] {
            for colour in [0u8, 1, 2] {
                let drawn = span_colour(&span(SpanStyle::Species(colour), false), colours);
                assert_eq!(
                    drawn.to_linear().to_f32_array(),
                    species_colour(colour, colours)
                );
            }
        }
        let positive = span_colour(&span(SpanStyle::Positive, false), 6).to_srgba();
        assert!(positive.green > positive.red && positive.green > positive.blue);
        let negative = span_colour(&span(SpanStyle::Negative, false), 6).to_srgba();
        assert!(negative.red > negative.green && negative.red > negative.blue);
        for style in [
            SpanStyle::Plain,
            SpanStyle::Positive,
            SpanStyle::Negative,
            SpanStyle::Dim,
        ] {
            assert_eq!(span_colour(&span(style, true), 6), Color::BLACK);
        }
        assert!(SELECTED_BACKGROUND.to_srgba().green > 0.8);
    }

    /// Design 2.10: the mean time of one `panel_model` call, for the verifier to run in
    /// release. The bar is under 0.1 ms per call; it is asserted only in a release build.
    #[test]
    #[ignore = "timing; run with --release -- --ignored --nocapture"]
    fn panel_model_timing() {
        for colours in [6usize, 256] {
            let state = state_with(Some(varied(colours)));
            let mut controls = controls_for(&state);
            controls.cursor = weight(colours - 1, colours / 2);
            let calls = 10_000u32;
            let start = std::time::Instant::now();
            let mut spans = 0usize;
            for _ in 0..calls {
                spans += std::hint::black_box(panel_model(&state, &controls))
                    .spans
                    .len();
            }
            let mean_ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(calls);
            println!(
                "panel_model, {colours} colours: {mean_ms:.5} ms per call ({} spans)",
                spans / calls as usize
            );
            if !cfg!(debug_assertions) {
                assert!(mean_ms < 0.1, "{colours} colours: {mean_ms} ms");
            }
        }
    }

    /// The same bar for a rule set with conversions: the block is a few spans more.
    #[test]
    #[ignore = "timing; run with --release -- --ignored --nocapture"]
    fn panel_model_timing_with_conversions() {
        for (name, rules) in [("cycle", cycle()), ("twelve rules", many_conversions(12))] {
            let state = state_with(Some(rules));
            let controls = controls_for(&state);
            let calls = 10_000u32;
            let start = std::time::Instant::now();
            let mut spans = 0usize;
            for _ in 0..calls {
                spans += std::hint::black_box(panel_model(&state, &controls))
                    .spans
                    .len();
            }
            let mean_ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(calls);
            println!(
                "panel_model, {name}: {mean_ms:.5} ms per call ({} spans)",
                spans / calls as usize
            );
            if !cfg!(debug_assertions) {
                assert!(mean_ms < 0.1, "{name}: {mean_ms} ms");
            }
        }
    }

    // --- energy ---

    /// The example of design section 12.4: predator (0), prey (1), grass (2). Predators turn
    /// prey into predators and gain 1.5; a predator starves to grass and grass to prey.
    fn chain() -> RuleSet {
        let energy = EnergySet::new(vec![3.0, 0.0, 6.0], vec![1.0, 0.0, 1.0], vec![2, 1, 1]);
        let eat = Conversion {
            by: 0,
            from: 1,
            to: 0,
            probability: 0.008,
            gain: 1.5,
        };
        RuleSet::new(3, vec![0.0; 9], Params::default())
            .unwrap()
            .with_energy(Some(energy.unwrap()))
            .unwrap()
            .with_conversions(Some(ConversionSet::new(60.0, vec![eat]).unwrap()))
            .unwrap()
    }

    /// Sixteen colours, no conversions, and an energy table in which the first `count` odd
    /// colours (at most 8) drain 0.5 per second from a start of their own number and starve
    /// to the colour below them. Every other colour has no drain.
    fn draining(count: usize) -> RuleSet {
        assert!(count <= 8);
        let colours = 16;
        let drains = |colour: usize| colour % 2 == 1 && colour / 2 < count;
        let energy = EnergySet::new(
            (0..colours).map(|colour| colour as f32).collect(),
            (0..colours)
                .map(|colour| if drains(colour) { 0.5 } else { 0.0 })
                .collect(),
            (0..colours)
                .map(|colour: usize| colour.saturating_sub(1))
                .collect(),
        )
        .unwrap();
        varied(colours).with_energy(Some(energy)).unwrap()
    }

    /// The lines of the model from the one that is exactly `first` up to the status line.
    fn lines_from(rules: RuleSet, first: &str) -> Vec<String> {
        let state = state_with(Some(rules));
        let text = panel_model(&state, &controls_for(&state)).text();
        assert!(text.is_ascii());
        assert!(text.lines().all(|line| line == line.trim_end()), "{text}");
        text.lines()
            .skip_while(|line| *line != first)
            .take_while(|line| *line != "library: test")
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn the_model_with_energy_is_this_exact_text() {
        let state = state_with(Some(chain()));
        let controls = controls_for(&state);
        let model = panel_model(&state, &controls);
        let expected = "\
rules: start     seed 7
        0      1      2
 0   +0.00  +0.00  +0.00
 1   +0.00  +0.00  +0.00
 2   +0.00  +0.00  +0.00
selected: force on colour 0 from colour 0 = 0.0
   r_repel          25
   r_peak           50
   r_attract        75
   force_strength   100
   friction         2
   max_speed        200
conversion  radius 60
   0 + 1 -> 0   p 0.008  gain 1.5
energy
   0  start 3  drain 1  -> 2
   2  start 6  drain 1  -> 1
library: test
arrows move | Tab matrix/params | -/= change (Shift fine) | N random | [ ] library
S save | Space pause | . step | R next seed | Shift+R same seed | F view | H hide";
        assert_eq!(model.text(), expected);
        assert!(model.text().is_ascii());
        assert!(model.text().lines().all(|line| line == line.trim_end()));
        assert!(model.spans.iter().all(|span| !span.text.is_empty()));
        // Pure: the same state and controls give the same model.
        assert_eq!(panel_model(&state, &controls), model);
    }

    #[test]
    fn without_energy_the_model_has_no_energy_block_and_no_gain() {
        // The same rule set with its gain zeroed and its table removed: the model is the
        // model with energy less the block and the gain, and it is exactly the model a rule
        // set that never had energy gives.
        let with_energy = chain();
        let eat = Conversion {
            gain: 0.0,
            ..with_energy.conversions().unwrap().rules()[0]
        };
        let conversions = ConversionSet::new(60.0, vec![eat]).unwrap();
        let stripped = with_energy
            .with_conversions(Some(conversions.clone()))
            .unwrap()
            .with_energy(None)
            .unwrap();
        assert_eq!(stripped.energy(), None);
        let never = RuleSet::new(3, vec![0.0; 9], Params::default())
            .unwrap()
            .with_conversions(Some(conversions))
            .unwrap();

        let state = state_with(Some(with_energy));
        let with = panel_model(&state, &controls_for(&state));
        let state = state_with(Some(stripped));
        let without = panel_model(&state, &controls_for(&state));
        let state = state_with(Some(never));
        assert_eq!(without, panel_model(&state, &controls_for(&state)));

        assert!(!without.text().contains("energy"));
        assert!(!without.text().contains("gain"));
        // (`start` alone is the name on the first line.)
        assert!(!without.text().contains("  start "));
        assert!(!without.text().contains("drain"));
        assert!(
            without
                .text()
                .contains("conversion  radius 60\n   0 + 1 -> 0   p 0.008\nlibrary: test\n")
        );
        let block = "energy\n   0  start 3  drain 1  -> 2\n   2  start 6  drain 1  -> 1\n";
        assert_eq!(
            with.text().replace(block, "").replace("  gain 1.5", ""),
            without.text()
        );

        // A rule set with neither part: nothing of either block.
        let state = state_with(Some(three_colours()));
        let plain = panel_model(&state, &controls_for(&state)).text();
        for word in ["energy", "gain", "conversion", "->", "  start ", "drain"] {
            assert!(!plain.contains(word), "{word} in {plain}");
        }
    }

    #[test]
    fn the_two_colours_of_an_energy_line_are_species_spans_and_nothing_in_the_block_is_selected() {
        let state = state_with(Some(chain()));
        let mut controls = controls_for(&state);
        let model = panel_model(&state, &controls);
        // Headers, row labels, the rule's `by`, `from`, `to`, then each energy line's colour
        // and its `starve_to`.
        let expected: Vec<(String, u8)> = [0u8, 1, 2, 0, 1, 2, 0, 1, 0, 0, 2, 2, 1]
            .iter()
            .map(|&colour| (colour.to_string(), colour))
            .collect();
        assert_eq!(species_spans(&model), expected);

        // From the `energy` line on: four species spans, each exactly its number, and the
        // text between them is plain.
        let block_start = model
            .spans
            .iter()
            .position(|span| span.text.ends_with("\nenergy\n   "))
            .expect("the energy line follows the conversion block in one plain span");
        let block = &model.spans[block_start + 1..];
        let texts: Vec<(&str, SpanStyle)> = block
            .iter()
            .take(7)
            .map(|span| (span.text.as_str(), span.style))
            .collect();
        assert_eq!(
            texts,
            [
                ("0", SpanStyle::Species(0)),
                ("  start 3  drain 1  -> ", SpanStyle::Plain),
                ("2", SpanStyle::Species(2)),
                ("\n   ", SpanStyle::Plain),
                ("2", SpanStyle::Species(2)),
                ("  start 6  drain 1  -> ", SpanStyle::Plain),
                ("1", SpanStyle::Species(1)),
            ]
        );
        assert!(block.iter().all(|span| !span.selected));

        // Wherever the cursor is, exactly one span is selected and it is in neither block.
        let mut targets: Vec<Target> = ParamField::ALL.into_iter().map(Target::Param).collect();
        targets.push(weight(2, 2));
        for target in targets {
            controls.cursor = target;
            let model = panel_model(&state, &controls);
            let chosen = selected(&model);
            assert_eq!(chosen.len(), 1, "{target:?}");
            for word in ["->", "start", "gain", "energy"] {
                assert!(!chosen[0].text.contains(word), "{target:?}");
            }
            assert!(
                model.text().contains(
                    "energy\n   0  start 3  drain 1  -> 2\n   2  start 6  drain 1  -> 1\n"
                )
            );
        }
    }

    #[test]
    fn energy_without_conversions_shows_the_block_right_after_the_parameters() {
        let energy = EnergySet::new(vec![0.5, 2.0, 0.0], vec![0.25, 0.0, 1.0], vec![1, 1, 2]);
        let rules = three_colours().with_energy(Some(energy.unwrap())).unwrap();
        let state = state_with(Some(rules));
        let text = panel_model(&state, &controls_for(&state)).text();
        // Short decimals, a colour that starves to itself, a start of zero, and no line for
        // colour 1, which has no drain.
        assert!(
            text.contains(
                "   max_speed        200\nenergy\n   0  start 0.5  drain 0.25  -> 1\n   \
                 2  start 0  drain 1  -> 2\nlibrary: test\n"
            ),
            "{text}"
        );
        assert!(!text.contains("conversion"));
        assert!(!text.contains("gain"));
    }

    #[test]
    fn an_energy_table_in_which_no_colour_drains_shows_the_energy_line_alone() {
        assert_eq!(lines_from(draining(0), "energy"), ["energy"]);
    }

    #[test]
    fn at_most_six_draining_colours_are_listed_and_the_rest_are_counted() {
        assert_eq!(ENERGY_SHOWN, 6);
        // Up to six: every draining colour, none of the others, and no count.
        for count in [1, 5, 6] {
            let lines = lines_from(draining(count), "energy");
            assert_eq!(lines.len(), 1 + count, "{lines:?}");
            assert_eq!(lines[0], "energy");
            assert_eq!(lines[1], "   1  start 1  drain 0.5  -> 0");
            assert!(lines.iter().all(|line| !line.contains("more")));
        }
        assert_eq!(
            lines_from(draining(7), "energy"),
            [
                "energy",
                "   1  start 1  drain 0.5  -> 0",
                "   3  start 3  drain 0.5  -> 2",
                "   5  start 5  drain 0.5  -> 4",
                "   7  start 7  drain 0.5  -> 6",
                "   9  start 9  drain 0.5  -> 8",
                "   11  start 11  drain 0.5  -> 10",
                "   + 1 more",
            ]
        );
        // The count is of draining colours left out, not of all colours left out.
        let eight = lines_from(draining(8), "energy");
        assert_eq!(eight.len(), 8);
        assert_eq!(eight[6], "   11  start 11  drain 0.5  -> 10");
        assert_eq!(eight[7], "   + 2 more");
    }

    #[test]
    fn with_energy_every_conversion_line_ends_in_its_gain_and_both_blocks_keep_their_limits() {
        // Twelve rules with gains 0, 0.25, 0.5, ... and a table in which all four colours
        // drain: seven lines of conversions with a count, then the energy block.
        let base = many_conversions(12);
        let energy = EnergySet::new(vec![4.0; 4], vec![2.0; 4], vec![1, 2, 3, 0]).unwrap();
        let gains: Vec<Conversion> = base
            .conversions()
            .unwrap()
            .rules()
            .iter()
            .enumerate()
            .map(|(index, rule)| Conversion {
                gain: index as f32 * 0.25,
                ..*rule
            })
            .collect();
        let rules = base
            .with_energy(Some(energy))
            .unwrap()
            .with_conversions(Some(ConversionSet::new(7.5, gains).unwrap()))
            .unwrap();
        assert_eq!(
            lines_from(rules.clone(), "conversion  radius 7.5"),
            [
                "conversion  radius 7.5",
                "   0 + 1 -> 0   p 0.125  gain 0",
                "   0 + 2 -> 0   p 0.125  gain 0.25",
                "   0 + 3 -> 0   p 0.125  gain 0.5",
                "   1 + 0 -> 1   p 0.125  gain 0.75",
                "   1 + 2 -> 1   p 0.125  gain 1",
                "   1 + 3 -> 1   p 0.125  gain 1.25",
                "   + 6 more",
                "energy",
                "   0  start 4  drain 2  -> 1",
                "   1  start 4  drain 2  -> 2",
                "   2  start 4  drain 2  -> 3",
                "   3  start 4  drain 2  -> 0",
            ]
        );

        // The same rules with the gains zeroed and the table removed: the lines stage 1
        // pinned, with no gain on them.
        let zeroed = ConversionSet::new(7.5, base.conversions().unwrap().rules().to_vec());
        let stripped = rules
            .with_conversions(Some(zeroed.unwrap()))
            .unwrap()
            .with_energy(None)
            .unwrap();
        let lines = lines_from(stripped, "conversion  radius 7.5");
        assert_eq!(lines.len(), 8);
        assert_eq!(lines[1], "   0 + 1 -> 0   p 0.125");
        assert_eq!(lines[7], "   + 6 more");
    }

    // --- through the app ---

    fn headless(rules: Option<RuleSet>) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            // One fixed step per frame, so "idle" frames are frames in which the
            // simulation moves.
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_micros(
                16_667,
            )))
            .insert_resource(HostRes(Box::new(MemoryHost::default())))
            .add_plugins((
                SimPlugin {
                    config: small(),
                    seed: SEED,
                    rules: rules.clone(),
                },
                ControlsPlugin {
                    seed: SEED,
                    named: rules.map(|_| "start".to_owned()),
                    library: vec![LibraryEntry {
                        name: "three".to_owned(),
                        rules: three_colours(),
                    }],
                    status: "library: test".to_owned(),
                    warnings: Vec::new(),
                },
                PanelPlugin,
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

    fn root(app: &mut App) -> Entity {
        let world = app.world_mut();
        world
            .query_filtered::<Entity, With<PanelRoot>>()
            .single(world)
            .unwrap()
    }

    /// The span entities in the order the panel shows them.
    fn span_entities(app: &mut App) -> Vec<Entity> {
        let root = root(app);
        app.world()
            .get::<Children>(root)
            .map(|children| children.iter().collect())
            .unwrap_or_default()
    }

    /// The text the entities show: the root's own text followed by its spans in order.
    fn drawn_text(app: &mut App) -> String {
        let root = root(app);
        let mut text = app.world().get::<Text>(root).unwrap().0.clone();
        for entity in span_entities(app) {
            text.push_str(&app.world().get::<TextSpan>(entity).unwrap().0);
        }
        text
    }

    fn model_now(app: &App) -> PanelModel {
        panel_model(
            app.world().resource::<SimState>(),
            app.world().resource::<Controls>(),
        )
    }

    #[test]
    fn the_plugin_spawns_one_root_at_the_top_left_with_the_model_as_spans() {
        let mut app = headless(Some(three_colours()));
        let world = app.world_mut();
        assert_eq!(
            world
                .query_filtered::<(), With<PanelRoot>>()
                .iter(world)
                .count(),
            1
        );
        let root = root(&mut app);
        let world = app.world();
        let node = world.get::<Node>(root).unwrap();
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(node.left, Val::Px(8.0));
        assert_eq!(node.top, Val::Px(8.0));
        assert_eq!(node.padding, UiRect::all(Val::Px(6.0)));
        let background = world.get::<BackgroundColor>(root).unwrap().0.to_srgba();
        assert_eq!(
            (background.red, background.green, background.blue),
            (0.0, 0.0, 0.0)
        );
        assert!(background.alpha > 0.0 && background.alpha < 1.0);
        assert_eq!(
            world.get::<TextLayout>(root).unwrap().linebreak,
            LineBreak::NoWrap
        );
        assert_eq!(world.get::<Visibility>(root), Some(&Visibility::Inherited));

        // One entity per span of the model, in order, with the model's text and colours.
        let model = model_now(&app);
        let entities = span_entities(&mut app);
        assert_eq!(entities.len(), model.spans.len());
        let world = app.world();
        let mut highlighted = 0;
        for (entity, span) in entities.iter().zip(&model.spans) {
            assert_eq!(world.get::<TextSpan>(*entity).unwrap().0, span.text);
            assert_eq!(
                world.get::<TextColor>(*entity).unwrap().0,
                span_colour(span, 3)
            );
            let background = world.get::<TextBackgroundColor>(*entity);
            assert_eq!(background.is_some(), span.selected, "{span:?}");
            if let Some(background) = background {
                assert_eq!(background.0, SELECTED_BACKGROUND);
                highlighted += 1;
            }
        }
        assert_eq!(highlighted, 1);
        assert_eq!(drawn_text(&mut app), model.text());
        assert!(drawn_text(&mut app).starts_with("rules: start     seed 7\n"));
        // Every `TextSpan` in the world belongs to the panel.
        let world = app.world_mut();
        let all = world.query::<&TextSpan>().iter(world).count();
        assert_eq!(all, entities.len());
    }

    #[test]
    fn a_hundred_idle_frames_leave_the_span_entities_alone_and_one_nudge_replaces_them() {
        let mut app = headless(Some(three_colours()));
        let before = span_entities(&mut app);
        assert!(!before.is_empty());
        let steps = app.world().resource::<SimState>().sim.step_count();
        let text = drawn_text(&mut app);

        for _ in 0..100 {
            app.update();
        }
        // The simulation ran; the panel's entities are the very same ones.
        assert!(app.world().resource::<SimState>().sim.step_count() > steps + 50);
        assert_eq!(span_entities(&mut app), before);
        assert_eq!(drawn_text(&mut app), text);

        tap(&mut app, &[KeyCode::Equal]);
        let after = span_entities(&mut app);
        assert!(!after.is_empty());
        for entity in &before {
            assert!(!after.contains(entity), "{entity:?} was kept");
            assert!(app.world().get_entity(*entity).is_err(), "{entity:?} lives");
        }
        let world = app.world_mut();
        let all = world.query::<&TextSpan>().iter(world).count();
        assert_eq!(all, after.len());
        let shown = drawn_text(&mut app);
        assert_eq!(shown, model_now(&app).text());
        assert!(
            shown.starts_with("rules: start (edited)     seed 7\n"),
            "{shown}"
        );
        assert!(shown.contains("\n 0   +0.50  +0.70  -0.50\n"), "{shown}");
        assert!(shown.contains("\nforce on colour 0 from colour 0 = 0.5\n"));

        // And then it is quiet again.
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(span_entities(&mut app), after);
    }

    #[test]
    fn moving_the_cursor_and_pausing_redraw_the_panel() {
        let mut app = headless(Some(three_colours()));
        let before = span_entities(&mut app);
        tap(&mut app, &[KeyCode::ArrowRight]);
        let moved = span_entities(&mut app);
        assert_ne!(moved, before);
        assert!(drawn_text(&mut app).contains("selected: force on colour 0 from colour 1 = 0.7\n"));
        let highlighted: Vec<String> = moved
            .iter()
            .filter(|entity| app.world().get::<TextBackgroundColor>(**entity).is_some())
            .map(|entity| app.world().get::<TextSpan>(*entity).unwrap().0.clone())
            .collect();
        assert_eq!(highlighted, ["+0.70"]);

        tap(&mut app, &[KeyCode::Space]);
        let steps = app.world().resource::<SimState>().sim.step_count();
        let first = drawn_text(&mut app).lines().next().unwrap().to_owned();
        assert_eq!(
            first,
            format!("rules: start     seed 7     PAUSED at step {steps}")
        );
        // Paused frames are idle frames.
        let paused = span_entities(&mut app);
        for _ in 0..10 {
            app.update();
        }
        assert_eq!(span_entities(&mut app), paused);
        // One step while paused shows the new count.
        tap(&mut app, &[KeyCode::Period]);
        let first = drawn_text(&mut app).lines().next().unwrap().to_owned();
        assert_eq!(
            first,
            format!("rules: start     seed 7     PAUSED at step {}", steps + 1)
        );
    }

    #[test]
    fn a_library_switch_redraws_the_matrix_at_the_new_size() {
        let mut app = headless(None);
        assert_eq!(drawn_text(&mut app).lines().count(), 18);
        assert!(drawn_text(&mut app).starts_with("rules: random per seed     seed 7\n"));
        tap(&mut app, &[KeyCode::BracketRight]);
        let shown = drawn_text(&mut app);
        assert_eq!(shown.lines().count(), 15);
        assert!(shown.starts_with("rules: three     seed 7\n"), "{shown}");
        assert!(shown.contains("\nlibrary: three (1 of 1)\n"), "{shown}");
    }

    #[test]
    fn h_hides_and_shows_the_root() {
        let mut app = headless(Some(three_colours()));
        let root = root(&mut app);
        let visibility = |app: &App| *app.world().get::<Visibility>(root).unwrap();
        assert_eq!(visibility(&app), Visibility::Inherited);
        let spans = span_entities(&mut app);

        tap(&mut app, &[KeyCode::KeyH]);
        assert_eq!(visibility(&app), Visibility::Hidden);
        assert!(!app.world().resource::<Controls>().panel_visible);
        // Hiding changes nothing else: the same spans, the same simulation rules.
        assert_eq!(span_entities(&mut app), spans);
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(visibility(&app), Visibility::Hidden);

        // While hidden the model is still followed, so the panel is right when it returns.
        tap(&mut app, &[KeyCode::ArrowDown]);
        assert!(drawn_text(&mut app).contains("selected: force on colour 1 from colour 0"));

        tap(&mut app, &[KeyCode::KeyH]);
        assert_eq!(visibility(&app), Visibility::Inherited);
        assert!(app.world().resource::<Controls>().panel_visible);
        assert_eq!(
            app.world().resource::<SimState>().sim.rules(),
            &three_colours()
        );
    }
}
