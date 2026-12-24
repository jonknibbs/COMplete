//! `bench`: how long emulation takes on this computer, per frame, with the
//! Original and the Enhanced sound. (`profile` measures the emulated CPU
//! instead, and gives the same report on every computer.)
//!
//! Every run starts from the same state and only `run_frame` is timed. The
//! best run is the one to compare: other programs can only slow a run down.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gc_core::system::REFRESH_UHZ;
use gc_core::{StopReason, System};
use gc_host::sound_choice::SoundChoice;

use crate::args::{AnyResult, Press, StateArgs, Tap, parse_press, parse_tap};
use crate::harness::{apply_input, finish_state, start_system};

const STYLES: [(&str, SoundChoice); 2] =
    [("original", SoundChoice::ORIGINAL), ("enhanced", SoundChoice::ENHANCED)];
/// A results file is a few short lines.
const MAX_RESULTS_BYTES: u64 = 64 * 1024;

#[derive(clap::Args)]
pub struct BenchArgs {
    /// Not with --fixture, which supplies the cart.
    #[arg(long, required_unless_present = "fixture")]
    pub cart: Option<PathBuf>,
    /// Frames in each run.
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u64).range(1..))]
    pub frames: u64,
    /// Runs with each sound style; the styles take turns.
    #[arg(long, default_value_t = 5, value_parser = clap::value_parser!(u32).range(1..))]
    pub runs: u32,
    /// Scripted input, as for `run`.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted stylus taps, as for `run`.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    /// Write the results to FILE, for a later --against.
    #[arg(long, value_name = "FILE")]
    pub save: Option<PathBuf>,
    /// Compare with results another build saved for the same scene.
    #[arg(long, value_name = "FILE")]
    pub against: Option<PathBuf>,
    #[command(flatten)]
    pub state: StateArgs,
}

/// One sound style's milliseconds per frame.
#[derive(Clone, Debug, PartialEq)]
struct Timing {
    style: String,
    best: f64,
    median: f64,
}

impl Timing {
    /// From the time per frame of each run (at least one).
    fn new(style: &str, mut runs: Vec<f64>) -> Self {
        runs.sort_by(f64::total_cmp);
        let middle = runs.len() / 2;
        let median = if runs.len() % 2 == 1 { runs[middle] } else { (runs[middle - 1] + runs[middle]) / 2.0 };
        Timing { style: style.to_owned(), best: runs[0], median }
    }
}

/// The results file: the scene on the first line, then a line per style.
fn write_results(scene: &str, timings: &[Timing]) -> String {
    let mut out = format!("# {scene}\n");
    for t in timings {
        out.push_str(&format!("{}\t{:.4}\t{:.4}\n", t.style, t.best, t.median));
    }
    out
}

fn parse_results(text: &str, scene: &str) -> Result<Vec<Timing>, String> {
    let mut lines = text.lines();
    let was = lines
        .next()
        .and_then(|line| line.strip_prefix("# "))
        .ok_or("not a file written by bench --save")?;
    if was != scene {
        return Err(format!("saved for another scene ({was}); this one is {scene}"));
    }
    let timings = lines
        .map(|line| parse_timing(line).ok_or_else(|| format!("bad line: {line}")))
        .collect::<Result<Vec<_>, _>>()?;
    if !timings.iter().map(|t| t.style.as_str()).eq(STYLES.iter().map(|(style, _)| *style)) {
        return Err("incomplete: it needs one line for each sound style".into());
    }
    Ok(timings)
}

fn parse_timing(line: &str) -> Option<Timing> {
    let fields: Vec<&str> = line.split('\t').collect();
    let [style, best, median] = fields[..] else {
        return None;
    };
    let ms = |text: &str| text.parse::<f64>().ok().filter(|ms| ms.is_finite() && *ms > 0.0);
    Some(Timing { style: style.to_owned(), best: ms(best)?, median: ms(median)? })
}

fn load_results(path: &Path, scene: &str) -> AnyResult<Vec<Timing>> {
    let failed = |e: String| format!("{}: {e}", path.display());
    let text = gc_core::file::read_text_capped(path, MAX_RESULTS_BYTES).map_err(|e| failed(e.to_string()))?;
    Ok(parse_results(&text, scene).map_err(failed)?)
}

/// Identifies what was timed, so only like is compared with like.
fn scene(args: &BenchArgs) -> String {
    let name = match (&args.state.fixture, &args.cart) {
        (Some(fixture), _) => format!("fixture {fixture}"),
        (None, Some(cart)) => cart.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        (None, None) => String::new(),
    };
    let state = &args.state;
    let patches = &state.patches;
    let options = format!(
        "{:?}",
        (
            (&args.press, &args.tap, &state.load_state, &state.cheats, &state.cheats_file),
            (&patches.enable, &patches.disable, &patches.files, &patches.defs),
            (state.overclock, state.dma_timing, state.mame_irq),
        )
    );
    format!("{name}, {} frames, options {:08X}", args.frames, gc_core::crc32::crc32(options.as_bytes()))
}

/// Milliseconds per frame over one run from the system's present state.
fn time_run(sys: &mut System, start: u64, args: &BenchArgs) -> AnyResult<f64> {
    let mut spent = Duration::ZERO;
    for _ in 0..args.frames {
        apply_input(sys, start, &args.press, &args.tap);
        let begun = Instant::now();
        let reason = sys.run_frame();
        spent += begun.elapsed();
        if reason != StopReason::Done {
            return Err(format!("stopped at frame {}: {reason:?}", sys.frame() - start).into());
        }
        sys.audio_mut().clear_samples();
    }
    Ok(spent.as_secs_f64() * 1000.0 / args.frames as f64)
}

pub fn run(roms: &Option<PathBuf>, args: BenchArgs) -> AnyResult<()> {
    let scene = scene(&args);
    // Read first: a bad file should not cost a whole bench.
    let before = args.against.as_deref().map(|path| load_results(path, &scene)).transpose()?;
    let (mut sys, start) = start_system(roms, &args.cart, &args.state)?;
    let state = sys.save_state();
    let mut runs = [const { Vec::new() }; STYLES.len()];
    for _ in 0..args.runs {
        for ((_, choice), times) in STYLES.iter().zip(&mut runs) {
            sys.load_state(&state)?;
            choice.apply(sys.audio_mut());
            sys.audio_mut().set_capture(true);
            times.push(time_run(&mut sys, start, &args)?);
        }
    }
    let timings: Vec<Timing> =
        STYLES.iter().zip(runs).map(|((style, _), times)| Timing::new(style, times)).collect();

    println!("{scene}, {} runs each; ms per frame", args.runs);
    let real_time = 1e9 / REFRESH_UHZ as f64;
    for t in &timings {
        let was = before.iter().flatten().find(|b| b.style == t.style).map_or(String::new(), |b| {
            format!("  was {:.3} ({:+.0}%)", b.best, (t.best / b.best - 1.0) * 100.0)
        });
        println!(
            "{:<9} best {:.3}  median {:.3}  {:.1}x real time{was}",
            t.style,
            t.best,
            t.median,
            real_time / t.best
        );
    }
    if let Some(path) = &args.save {
        fs::write(path, write_results(&scene, &timings))?;
    }
    finish_state(&sys, &args.state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_and_median_of_the_runs() {
        let odd = Timing::new("original", vec![3.0, 1.0, 2.0]);
        assert_eq!((odd.best, odd.median), (1.0, 2.0));
        let even = Timing::new("original", vec![4.0, 1.0, 2.0, 3.0]);
        assert_eq!((even.best, even.median), (1.0, 2.5));
    }

    #[test]
    fn saved_results_read_back_for_the_same_scene_only() {
        let timings = vec![Timing::new("original", vec![1.25]), Timing::new("enhanced", vec![2.5])];
        let text = write_results("fixture a, 300 frames", &timings);
        assert_eq!(parse_results(&text, "fixture a, 300 frames").unwrap(), timings);
        assert!(parse_results(&text, "fixture b, 300 frames").unwrap_err().contains("another scene"));
    }

    #[test]
    fn corrupt_results_are_refused() {
        for text in ["", "original\t1\t1", "# s\noriginal\t1", "# s\noriginal\tx\t1", "# s\noriginal\t0\t1", "# s\na\tNaN\t1"] {
            assert!(parse_results(text, "s").is_err(), "{text:?}");
        }
        // Cut short after a whole line, or a line twice.
        for text in ["# s\n", "# s\noriginal\t1\t1\n", "# s\noriginal\t1\t1\noriginal\t1\t1\n"] {
            assert!(parse_results(text, "s").unwrap_err().contains("incomplete"), "{text:?}");
        }
    }
}
