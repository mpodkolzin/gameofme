//! What `show` prints about an external run: all that the one who proposes its candidates gets to
//! see (design section 6).
//!
//! It holds the archive with the rule texts, and for each place of the last generation what became
//! of it, in words. The simulation seeds are not in it: whoever proposes may not name them, so
//! the runs of a candidate are called start 1, start 2 and so on, in the order of
//! [`Protocol::seeds`](super::archive::Protocol::seeds), and the run's own seed is left out too.
//! That keeps them out of sight, not secret: they are in the run's manifest.

use serde::Serialize;

use super::archive::{Outcome, Protocol, Stage, Verdict};
use super::cli::{CELLS, Counts, sum_of_qualities};
use super::judge::COMPARED_GENERATIONS;
use super::measure::{
    Cell, DRIFT_RATIOS, Drift, Gate, MAX_AT_SPEED_CAP, MAX_CLUSTERED_CHANGE, MAX_LARGEST,
    MAX_SPEED_SHARE, MAX_SPEED_SPREAD, MIN_CLUSTERED, MIN_CLUSTERS, MIN_SPEED, Run, SeedFigures,
    Window,
};
use super::store::{History, Scored, render};

#[derive(Serialize)]
struct Brief<'a> {
    kind: &'static str,
    run_id: &'a str,
    /// Whether the run has the settings of the search; the figures of one that has not cannot be
    /// compared with it.
    search_protocol: bool,
    generations: u32,
    /// What is left of the budget.
    generations_left: u32,
    /// The places of a generation.
    population: usize,
    cells_filled: usize,
    cells: usize,
    sum_of_qualities: f64,
    archive: Vec<BriefElite<'a>>,
    last_generation: Option<BriefGeneration<'a>>,
}

#[derive(Serialize)]
struct BriefElite<'a> {
    cell: Cell,
    /// The quality of the worst start, which a candidate must beat to take the cell.
    lowest: f64,
    mean: f64,
    candidate: String,
    /// The number of earlier elites of the cell.
    replaced: usize,
    figures: Vec<Start<'a>>,
    rules: String,
}

#[derive(Serialize)]
struct BriefGeneration<'a> {
    generation: u32,
    counts: Counts,
    /// The places that were used up without a rule set to simulate.
    unusable: usize,
    candidates: Vec<BriefCandidate<'a>>,
}

#[derive(Serialize)]
struct BriefCandidate<'a> {
    index: usize,
    /// `None` in generation 1, and for a place without a file.
    file: Option<&'a str>,
    expectation: Option<&'a str>,
    result: String,
    figures: Vec<Start<'a>>,
}

/// [`SeedFigures`] without the seed.
#[derive(Serialize)]
struct Start<'a> {
    standard: &'a Window,
    late: Option<&'a Window>,
}

fn starts(figures: &[SeedFigures]) -> Vec<Start<'_>> {
    figures
        .iter()
        .map(|of_seed| Start {
            standard: &of_seed.standard,
            late: of_seed.late.as_ref(),
        })
        .collect()
}

/// The document as JSON.
pub(super) fn show(history: &History) -> String {
    let archive = history.archive.elites().map(|(cell, elite)| BriefElite {
        cell,
        lowest: elite.judged.lowest,
        mean: elite.judged.mean,
        candidate: elite.candidate.id.to_string(),
        replaced: history.archive.history(cell).count() - 1,
        figures: starts(&elite.figures),
        rules: elite.candidate.rule_text(),
    });
    let mut candidates: Vec<BriefCandidate> = history
        .last
        .iter()
        .map(|one| {
            let index = one.evaluated.candidate.id.index;
            let proposal = history.proposals.get(index);
            BriefCandidate {
                index,
                file: proposal.and_then(|proposal| proposal.file.as_deref()),
                expectation: proposal.and_then(|proposal| proposal.expectation.as_deref()),
                result: in_words(one, history),
                figures: starts(&one.evaluated.figures),
            }
        })
        .collect();
    let scored = candidates.len();
    candidates.extend(history.proposals.iter().filter_map(|proposal| {
        let reason = proposal.unusable.as_ref()?;
        Some(BriefCandidate {
            index: proposal.index,
            file: proposal.file.as_deref(),
            expectation: proposal.expectation.as_deref(),
            result: format!("not simulated, and its place is used up: {reason}"),
            figures: Vec::new(),
        })
    }));
    candidates.sort_by_key(|one| one.index);
    render(&Brief {
        kind: "gameofme-evolution-brief",
        run_id: &history.run,
        search_protocol: history.manifest.protocol == Protocol::selection(),
        generations: history.generations,
        generations_left: COMPARED_GENERATIONS.saturating_sub(history.generations),
        population: history.manifest.population,
        cells_filled: history.archive.elites().count(),
        cells: CELLS,
        sum_of_qualities: sum_of_qualities(history),
        archive: archive.collect(),
        last_generation: (history.generations > 0).then(|| BriefGeneration {
            generation: history.generations,
            counts: Counts::of(&history.last),
            unusable: candidates.len() - scored,
            candidates,
        }),
    })
}

/// What became of a candidate of the last generation, and why.
fn in_words(one: &Scored, history: &History) -> String {
    let figures = &one.evaluated.figures;
    let after = |stage| match stage {
        Stage::FirstStandard => "the first standard run",
        Stage::AllStandard => "the standard runs",
        Stage::FirstLate => "the first late run",
        Stage::AllLate => "all runs",
    };
    let still = "rejected, no group motion: in at least one run no group moved as a whole, so its \
                 quality is 0";
    match one.evaluated.verdict {
        Verdict::Judged(judged) => {
            let (cell, quality) = (judged.cell, judged.lowest);
            match one.outcome {
                Outcome::Filled { .. } => {
                    format!("entered: the first in {cell}, with quality {quality:.4}")
                }
                Outcome::Improved { from, .. } => format!(
                    "entered: the new best of {cell}, with quality {quality:.4}; the one before \
                     had {from:.4}"
                ),
                Outcome::NoGroupMotion => still.to_owned(),
                _ => {
                    let best = history.archive.elite(cell);
                    let best = best.map_or(0.0, |elite| elite.judged.lowest);
                    format!(
                        "not better: it passed every gate with quality {quality:.4} in {cell}, \
                         where the best now has {best:.4}"
                    )
                }
            }
        }
        Verdict::Rejected { stage, gate } => format!(
            "rejected after {}, {}",
            after(stage),
            gate_in_words(gate, figures, &history.manifest.protocol)
        ),
        Verdict::NoGroupMotion { .. } => still.to_owned(),
        Verdict::Outclassed {
            stage,
            cell,
            bound,
            elite,
        } => format!(
            "not better: stopped after {}, when its quality could be at most {bound:.4} in \
             {cell}, where the best had {elite:.4}; later gates were not looked at",
            after(stage)
        ),
        Verdict::Panicked { .. } => "not scored: its simulation crashed, which is a bug in the \
                                     program and says nothing about the rule set"
            .to_owned(),
    }
}

/// Which gate failed, with the figures it looked at and its limits.
fn gate_in_words(gate: Gate, figures: &[SeedFigures], protocol: &Protocol) -> String {
    let name = |run| match run {
        Run::Standard => "standard",
        Run::Late => "late",
    };
    // The figures of one run, and what to call it.
    let at = |seed: u64, run| {
        let window = figures.iter().find(|one| one.seed == seed)?.window(run)?;
        let start = protocol.seeds.iter().position(|&known| known == seed)? + 1;
        Some((window, format!("in the {} run of start {start}", name(run))))
    };
    let of_every_start = |run, pick: fn(&Window) -> f64| -> Vec<f64> {
        let windows = figures.iter().filter_map(|one| one.window(run));
        windows.map(pick).collect()
    };
    let speed = |window: &Window| window.mean_speed;
    let unjudged = || "its figures cannot be judged".to_owned();
    match gate {
        Gate::Frozen { seed, run } => at(seed, run).map(|(window, place)| {
            format!(
                "too slow: the mean speed is {:.2} {place}; it must be at least {MIN_SPEED}",
                window.mean_speed
            )
        }),
        Gate::SpeedCap { seed, run } => at(seed, run).map(|(window, place)| {
            format!(
                "too fast: the mean speed is {:.1} and {:.1}% of the particles are at the speed \
                 cap {place}; at most {}% of the cap and {}% of the particles are allowed",
                window.mean_speed,
                100.0 * window.at_speed_cap,
                100.0 * MAX_SPEED_SHARE,
                100.0 * MAX_AT_SPEED_CAP
            )
        }),
        Gate::Gas { seed, run } => at(seed, run).map(|(window, place)| {
            format!(
                "too few clusters: {:.1}% of the particles are in {:.1} clusters {place}; at \
                 least {}% and {MIN_CLUSTERS} are needed",
                100.0 * window.clustered_fraction,
                window.cluster_count,
                100.0 * MIN_CLUSTERED
            )
        }),
        Gate::OneClump { seed, run } => at(seed, run).map(|(window, place)| {
            format!(
                "one big cluster: it holds {:.1}% of the particles {place}; at most {}% is allowed",
                100.0 * window.largest_cluster_fraction,
                100.0 * MAX_LARGEST
            )
        }),
        Gate::SeedSpread { run } => {
            let speeds: Vec<String> = of_every_start(run, speed)
                .iter()
                .map(|speed| format!("{speed:.1}"))
                .collect();
            Some(format!(
                "the starts differ too much: their mean speeds in the {} runs are {}; the \
                 standard deviation may be at most {MAX_SPEED_SPREAD} of the mean",
                name(run),
                speeds.join(", ")
            ))
        }
        Gate::Drift(drift) => {
            let (what, pick): (_, fn(&Window) -> f64) = match drift {
                Drift::Speed => ("mean speed", |window| window.mean_speed),
                Drift::ClusterCount => ("number of clusters", |window| window.cluster_count),
                Drift::ClusteredFraction => {
                    ("clustered fraction", |window| window.clustered_fraction)
                }
            };
            let [standard, late] = [Run::Standard, Run::Late].map(|run| {
                let values = of_every_start(run, pick);
                values.iter().sum::<f64>() / values.len().max(1) as f64
            });
            let limit = match drift {
                Drift::ClusteredFraction => {
                    format!("it may move by at most {MAX_CLUSTERED_CHANGE}")
                }
                _ => format!(
                    "the ratio must be from {} to {}",
                    DRIFT_RATIOS.start(),
                    DRIFT_RATIOS.end()
                ),
            };
            Some(format!(
                "still changing: over all starts the {what} is {standard:.2} in the standard runs \
                 and {late:.2} in the late ones; {limit}"
            ))
        }
        Gate::NoSeeds | Gate::Unmeasured { .. } | Gate::MissingLate { .. } | Gate::NoCell => None,
    }
    .unwrap_or_else(unjudged)
}

#[cfg(test)]
mod tests {
    use super::super::archive::{Archive, Strategy, propose, rejudge};
    use super::super::store::testing::{TempDir, figures_in, made_up_run, small};
    use super::*;

    /// Every reason has its figure and its limit in it, and none names a seed.
    #[test]
    fn a_rejection_says_what_was_found_and_what_is_allowed() {
        let protocol = Protocol {
            seeds: vec![71, 72],
            ..small()
        };
        let cell = Cell {
            speed: 2,
            clustered: 2,
        };
        let candidate = propose(&Archive::new(), Strategy::Random, 1, 1, 1)
            .unwrap()
            .remove(0);
        let words = |runs: (usize, usize), change: fn(&mut [SeedFigures])| {
            let mut figures = figures_in(cell, &protocol.seeds, 0.5);
            figures.truncate(runs.0);
            change(&mut figures);
            for one in &mut figures[runs.1..] {
                one.late = None;
            }
            let verdict = rejudge(&candidate, &figures, None, &Archive::new(), &protocol);
            match verdict {
                Some(Verdict::Rejected { gate, .. }) => gate_in_words(gate, &figures, &protocol),
                other => panic!("{other:?}"),
            }
        };
        for (found, expected) in [
            (
                words((1, 0), |f| f[0].standard.mean_speed = 3.0),
                "too slow: the mean speed is 3.00 in the standard run of start 1; it must be at \
                 least 5",
            ),
            (
                words((2, 0), |f| f[1].standard.at_speed_cap = 0.125),
                "too fast: the mean speed is 40.0 and 12.5% of the particles are at the speed cap \
                 in the standard run of start 2; at most 90% of the cap and 5% of the particles \
                 are allowed",
            ),
            (
                words((2, 1), |f| f[0].late.as_mut().unwrap().cluster_count = 2.5),
                "too few clusters: 60.0% of the particles are in 2.5 clusters in the late run of \
                 start 1; at least 5% and 3 are needed",
            ),
            (
                words((1, 0), |f| f[0].standard.largest_cluster_fraction = 0.5),
                "one big cluster: it holds 50.0% of the particles in the standard run of start 1; \
                 at most 25% is allowed",
            ),
            (
                words((2, 0), |f| f[1].standard.mean_speed = 100.0),
                "the starts differ too much: their mean speeds in the standard runs are 40.0, \
                 100.0; the standard deviation may be at most 0.2 of the mean",
            ),
            (
                words((2, 2), |f| {
                    for one in f {
                        one.late.as_mut().unwrap().mean_speed = 20.0;
                    }
                }),
                "still changing: over all starts the mean speed is 40.00 in the standard runs and \
                 20.00 in the late ones; the ratio must be from 0.8 to 1.25",
            ),
            (
                words((2, 2), |f| {
                    for one in f {
                        one.late.as_mut().unwrap().clustered_fraction = 0.75;
                    }
                }),
                "still changing: over all starts the clustered fraction is 0.60 in the standard \
                 runs and 0.75 in the late ones; it may move by at most 0.1",
            ),
        ] {
            assert_eq!(found, expected);
        }
    }

    #[test]
    fn generation_1_is_shown_too() {
        let temp = TempDir::new();
        let dir = temp.0.join("run");
        let cell = Cell {
            speed: 1,
            clustered: 1,
        };
        made_up_run(&dir, Strategy::External, 2, 3, &[(1, cell)]);
        let text = show(&History::read(&dir).unwrap());
        for needle in [
            "\"generations_left\": 9",
            "\"result\": \"entered: the first in s1c1, with quality 0.5000\"",
            "\"result\": \"rejected after the first standard run, too slow: ",
            "\"file\": null",
        ] {
            assert!(text.contains(needle), "{needle}: {text}");
        }
        assert!(!text.contains("seed"));
    }
}
