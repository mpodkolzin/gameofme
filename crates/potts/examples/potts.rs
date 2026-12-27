//! Measures the prototype's cells and draws them. `potts --help` lists the commands.

use std::fmt::Write as _;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use gameofme_potts::{
    BURN_IN, Gates, HELD_OUT_SEEDS, Kind, Limit, Potts, PottsParams, RunFigures, measured_steps,
    render, run_figures, standard_setup,
};

const USAGE: &str = "\
potts measure [--cells 1|50] [--seeds LIST] [--act STRENGTH]
    Prints every figure with pass or fail for each seed, then a summary.
    LIST is like 1-8 or 1,2,5-7. A STRENGTH of 0 selects the gates of the control.
    A failed gate does not change the exit code; a bad argument gives 2.
potts sheet [--cells 1|50] [--seed N] [--act STRENGTH] [--from STEP] [--every STEPS]
    Writes 12 frames as one PNG into the crate's out/ directory.
Defaults: 1 cell, seeds 1-8 for one cell and 1-4 for 50, sheet seed 1, Act strength 200,
from step 1000, a frame every 30 steps.";

const FRAMES: u64 = 12;
const COLUMNS: usize = 4;
/// Pixels per site, and between frames.
const SCALE: usize = 2;
const GAP: usize = 12;
const GAP_COLOUR: [u8; 3] = [235, 235, 235];
const DEFAULT_EVERY: u64 = 30;
const MAX_SEEDS: u64 = 1_000;
/// The last step a sheet may show. Several minutes away.
const MAX_STEP: u64 = 1_000_000;

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    Measure {
        cells: usize,
        seeds: Vec<u64>,
        act: f64,
    },
    Sheet {
        cells: usize,
        seed: u64,
        act: f64,
        from: u64,
        every: u64,
    },
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = parse(&args).and_then(|command| match command {
        Command::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Command::Measure { cells, seeds, act } => measure(cells, &seeds, act),
        Command::Sheet {
            cells,
            seed,
            act,
            from,
            every,
        } => sheet(cells, seed, act, from, every),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::from(2)
        }
    }
}

fn parse(args: &[String]) -> Result<Command, String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Command::Help);
    }
    let (name, rest) = args
        .split_first()
        .ok_or("expected a command, measure or sheet (see --help)")?;
    let allowed: &[&str] = match name.as_str() {
        "measure" => &["--cells", "--seeds", "--act"],
        "sheet" => &["--cells", "--seed", "--act", "--from", "--every"],
        _ => {
            return Err(format!(
                "unknown command {name:?}, expected measure or sheet"
            ));
        }
    };
    let mut given: Vec<(&str, &str)> = Vec::new();
    for pair in rest.chunks(2) {
        let flag = pair[0].as_str();
        if !allowed.contains(&flag) {
            return Err(format!("{name} does not take {flag:?} (see --help)"));
        }
        if given.iter().any(|(other, _)| *other == flag) {
            return Err(format!("{flag} is given twice"));
        }
        let value = pair.get(1).ok_or(format!("{flag} needs a value"))?;
        given.push((flag, value));
    }
    let value = |flag| given.iter().find(|(f, _)| *f == flag).map(|(_, v)| *v);
    let whole = |flag, default| value(flag).map_or(Ok(default), |text| number(flag, text));

    let cells = match value("--cells") {
        None | Some("1") => 1,
        Some("50") => 50,
        Some(other) => return Err(format!("--cells must be 1 or 50, got {other:?}")),
    };
    let act = match value("--act") {
        None => Kind::default().act_strength,
        Some(text) => text
            .parse()
            .map_err(|_| format!("--act must be a number, got {text:?}"))?,
    };
    params(act).validate().map_err(|error| error.to_string())?;
    if name == "measure" {
        let default = if cells == 1 { "1-8" } else { "1-4" };
        let seeds = seed_list(value("--seeds").unwrap_or(default))?;
        return Ok(Command::Measure { cells, seeds, act });
    }
    let (from, every) = (whole("--from", BURN_IN)?, whole("--every", DEFAULT_EVERY)?);
    if every == 0 {
        return Err("--every must be at least 1".into());
    }
    let last = every.saturating_mul(FRAMES - 1).saturating_add(from);
    if last > MAX_STEP {
        return Err(format!(
            "the last frame would be at step {last}, above {MAX_STEP}"
        ));
    }
    Ok(Command::Sheet {
        cells,
        seed: whole("--seed", 1)?,
        act,
        from,
        every,
    })
}

fn number(flag: &str, text: &str) -> Result<u64, String> {
    text.parse()
        .map_err(|_| format!("{flag} must be a whole number, got {text:?}"))
}

/// Reads a list like `1-8` or `1,2,5-7`.
fn seed_list(text: &str) -> Result<Vec<u64>, String> {
    let mut seeds = Vec::new();
    for part in text.split(',') {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let (first, last) = (number("--seeds", first)?, number("--seeds", last)?);
        if first > last {
            return Err(format!("--seeds has a range that runs backwards: {part}"));
        }
        if last - first >= MAX_SEEDS - seeds.len() as u64 {
            return Err(format!("--seeds takes at most {MAX_SEEDS} seeds"));
        }
        for seed in first..=last {
            if seeds.contains(&seed) {
                return Err(format!("--seeds has {seed} twice"));
            }
            seeds.push(seed);
        }
    }
    Ok(seeds)
}

fn params(act_strength: f64) -> PottsParams {
    let mut params = PottsParams::default();
    for kind in &mut params.kinds {
        kind.act_strength = act_strength;
    }
    params
}

/// The warning for seeds that are kept for one final run, if there are any among these.
fn held_out_warning(seeds: &[u64]) -> Option<String> {
    let held: Vec<String> = seeds
        .iter()
        .filter(|seed| HELD_OUT_SEEDS.contains(seed))
        .map(u64::to_string)
        .collect();
    (!held.is_empty()).then(|| {
        format!(
            "warning: held-out seeds asked for: {}. They are for one final run; do not tune on them.",
            held.join(", ")
        )
    })
}

fn measure(cells: usize, seeds: &[u64], act: f64) -> Result<(), String> {
    if let Some(warning) = held_out_warning(seeds) {
        eprintln!("{warning}");
    }
    let runs = run_all(seeds, |seed| {
        let setup = standard_setup(cells, seed);
        run_figures(params(act), &setup, BURN_IN, measured_steps(cells))
            .map_err(|error| error.to_string())
    })?;
    print!("{}", report(cells, seeds, act, &runs));
    Ok(())
}

/// Runs `job` for every seed on all processors. The results are in the order of the seeds.
fn run_all<T: Send>(
    seeds: &[u64],
    job: impl Fn(u64) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<Result<T, String>>>> =
        seeds.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..threads.min(seeds.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&seed) = seeds.get(index) else { break };
                    *slots[index].lock().unwrap() = Some(job(seed));
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().unwrap().expect("every seed was run"))
        .collect()
}

fn report(cells: usize, seeds: &[u64], act: f64, runs: &[RunFigures]) -> String {
    let gates = Gates::for_act_strength(act);
    let setup = standard_setup(cells, 0);
    let gate_name = match gates {
        Gates::Act => "Act",
        Gates::Control => "control (Act 0)",
    };
    let mut out = format!(
        "{cells} cell(s) on {}x{}, Act strength {act}, {BURN_IN} steps discarded, {} measured\n\
         Gate set: {gate_name}\n",
        setup.width,
        setup.height,
        measured_steps(cells),
    );
    let mut passed_seeds = 0;
    for (seed, run) in seeds.iter().zip(runs) {
        let _ = writeln!(out, "\nseed {seed} ({} samples)", run.samples);
        let checks = run.checks(gates);
        for check in &checks {
            let verdict = match check.passes() {
                Some(true) => "pass",
                Some(false) => "FAIL",
                None => "-",
            };
            let _ = writeln!(
                out,
                "  {:<27} {:>8.3}  {:<13} {verdict}",
                check.name,
                check.value,
                limit_text(check.limit)
            );
        }
        passed_seeds += usize::from(checks.iter().all(|check| check.passes() != Some(false)));
    }

    let _ = writeln!(
        out,
        "\nsummary, gate set {gate_name}: lowest and highest over the seeds"
    );
    let all: Vec<_> = runs.iter().map(|run| run.checks(gates)).collect();
    for row in 0..all.first().map_or(0, |checks| checks.len()) {
        let column = || all.iter().map(|checks| checks[row]);
        let lowest = column().map(|c| c.value).fold(f64::NAN, f64::min);
        let highest = column().map(|c| c.value).fold(f64::NAN, f64::max);
        let first = all[0][row];
        let verdict = if first.limit == Limit::Reported {
            "-".to_string()
        } else {
            let passed = column().filter(|c| c.passes() == Some(true)).count();
            format!("{passed} of {} pass", runs.len())
        };
        let _ = writeln!(
            out,
            "  {:<27} {lowest:>8.3} {highest:>8.3}  {:<13} {verdict}",
            first.name,
            limit_text(first.limit)
        );
    }
    let _ = writeln!(
        out,
        "seeds that pass every gate: {passed_seeds} of {}",
        seeds.len()
    );
    out
}

fn limit_text(limit: Limit) -> String {
    match limit {
        Limit::AtLeast(least) => format!("at least {least}"),
        Limit::AtMost(most) => format!("at most {most}"),
        Limit::Reported => "reported only".into(),
    }
}

fn sheet(cells: usize, seed: u64, act: f64, from: u64, every: u64) -> Result<(), String> {
    if let Some(warning) = held_out_warning(&[seed]) {
        eprintln!("{warning}");
    }
    let setup = standard_setup(cells, seed);
    let mut potts = Potts::new(params(act), &setup).map_err(|error| error.to_string())?;
    let mut frames = Vec::new();
    let mut steps = Vec::new();
    for frame in 0..FRAMES {
        while potts.step_count() < from + frame * every {
            potts.step();
        }
        frames.push(render(&potts));
        steps.push(potts.step_count());
    }
    let (width, height, pixels) = tile(&frames, setup.width as usize, setup.height as usize);
    let path = sheet_path(cells, seed, act);
    write_png(&path, width, height, &pixels)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    println!("{}", path.display());
    println!("{cells} cell(s), seed {seed}, Act strength {act}. Steps shown, as laid out:");
    for row in steps.chunks(COLUMNS) {
        let row: Vec<String> = row.iter().map(|step| format!("{step:>8}")).collect();
        println!("{}", row.join(""));
    }
    Ok(())
}

fn sheet_path(cells: usize, seed: u64, act: f64) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("out")
        .join(format!("sheet-cells{cells}-act{act}-seed{seed}.png"))
}

/// Lays RGB frames of the same size out in rows, enlarged, with a gap between them and round
/// the edge. Returns the width, the height and the pixels.
fn tile(frames: &[Vec<u8>], width: usize, height: usize) -> (usize, usize, Vec<u8>) {
    let (cell_w, cell_h) = (width * SCALE + GAP, height * SCALE + GAP);
    let full_w = COLUMNS * cell_w + GAP;
    let full_h = frames.len().div_ceil(COLUMNS) * cell_h + GAP;
    let mut pixels = GAP_COLOUR.repeat(full_w * full_h);
    for (index, frame) in frames.iter().enumerate() {
        let left = GAP + index % COLUMNS * cell_w;
        let top = GAP + index / COLUMNS * cell_h;
        for y in 0..height * SCALE {
            for x in 0..width * SCALE {
                let from = 3 * (y / SCALE * width + x / SCALE);
                let to = 3 * ((top + y) * full_w + left + x);
                pixels[to..to + 3].copy_from_slice(&frame[from..from + 3]);
            }
        }
    }
    (full_w, full_h, pixels)
}

fn write_png(
    path: &Path,
    width: usize,
    height: usize,
    pixels: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let file = BufWriter::new(File::create(path)?);
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_line(line: &str) -> Result<Command, String> {
        parse(
            &line
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn good_arguments_are_read() {
        let measure = |cells, seeds: &[u64], act| {
            let seeds = seeds.to_vec();
            Ok(Command::Measure { cells, seeds, act })
        };
        assert_eq!(
            parse_line("measure"),
            measure(1, &[1, 2, 3, 4, 5, 6, 7, 8], 200.0)
        );
        assert_eq!(
            parse_line("measure --act 0 --cells 50"),
            measure(50, &[1, 2, 3, 4], 0.0)
        );
        assert_eq!(
            parse_line("measure --seeds 9,1-3"),
            measure(1, &[9, 1, 2, 3], 200.0)
        );
        assert_eq!(
            parse_line("sheet --seed 2 --every 5"),
            Ok(Command::Sheet {
                cells: 1,
                seed: 2,
                act: 200.0,
                from: 1_000,
                every: 5
            })
        );
        assert_eq!(parse_line("measure --help"), Ok(Command::Help));
    }

    #[test]
    fn bad_arguments_give_a_one_line_error() {
        for line in [
            "",
            "measur",
            "measure 1",
            "measure --seed 1",
            "measure --cells",
            "measure --cells 2",
            "measure --cells 1 --cells 1",
            "measure --seeds x",
            "measure --seeds 3-1",
            "measure --seeds 1,1",
            "measure --seeds 1-",
            "measure --seeds 0-18446744073709551615",
            "measure --act x",
            "measure --act -1",
            "measure --act NaN",
            "sheet --seeds 1",
            "sheet --every 0",
            "sheet --from 18446744073709551615",
        ] {
            let error = parse_line(line).expect_err(line);
            assert!(
                !error.is_empty() && !error.contains('\n'),
                "{line}: {error}"
            );
        }
    }

    #[test]
    fn held_out_seeds_give_a_warning() {
        assert_eq!(held_out_warning(&[1, 8, 100, 117]), None);
        let warning = held_out_warning(&[1, 101, 116]).unwrap();
        assert!(warning.contains("101, 116."), "{warning}");
    }

    #[test]
    fn results_keep_the_order_of_the_seeds() {
        let seeds: Vec<u64> = (0..100).rev().collect();
        let doubled = run_all(&seeds, |seed| Ok(seed * 2)).unwrap();
        assert!(doubled.iter().zip(&seeds).all(|(d, s)| *d == s * 2));
        let failed = run_all(&seeds, |seed| {
            if seed == 5 {
                Err("five".to_string())
            } else {
                Ok(())
            }
        });
        assert_eq!(failed, Err("five".to_string()));
    }

    #[test]
    fn frames_are_laid_out_in_rows_with_a_gap() {
        let frames: Vec<Vec<u8>> = (0..12).map(|i| vec![i; 2 * 3 * 3]).collect();
        let (width, height, pixels) = tile(&frames, 2, 3);
        assert_eq!(width, 4 * 2 * SCALE + 5 * GAP);
        assert_eq!(height, 3 * 3 * SCALE + 4 * GAP);
        let at = |x: usize, y: usize| pixels[3 * (y * width + x)];
        assert_eq!(at(0, 0), GAP_COLOUR[0]);
        assert_eq!(at(GAP, GAP), 0);
        assert_eq!(at(GAP + 2 * SCALE, GAP), GAP_COLOUR[0]);
        assert_eq!(at(2 * GAP + 2 * SCALE, GAP), 1);
        assert_eq!(at(width - GAP - 1, height - GAP - 1), 11);
    }
}
