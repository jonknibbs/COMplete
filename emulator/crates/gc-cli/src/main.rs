//! Command-line tools for the Game.com core: ROM inspection, disassembly,
//! headless runs and instruction traces (for diffing against MAME).
//!
//! Layout: `args` holds shared clap types and parsers, `harness` builds a
//! configured `System`, and each subcommand lives in `cmd/<name>.rs`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// Suppresses informational startup messages (patches, cheats, state loads).
static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

macro_rules! note {
    ($($arg:tt)*) => {
        if !$crate::QUIET.load(std::sync::atomic::Ordering::Relaxed) {
            eprintln!($($arg)*);
        }
    };
}

mod args;
mod cmd;
mod fixture;
mod harness;

use args::{AnyResult, Press, Tap, parse_press, parse_tap};

#[derive(Parser)]
#[command(version, about = "Tiger Game.com emulator tools")]
struct Cli {
    /// Directory containing the BIOS (and usually carts). Defaults to $GC_ROM_DIR,
    /// then to the repository's `Roms` folder when it exists.
    #[arg(long, global = true, env = "GC_ROM_DIR")]
    roms: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // parsed once at startup
enum Cmd {
    /// Identify the BIOS files in the ROM directory.
    Bios,
    /// Show a cartridge's size, CRC and header.
    Info { cart: PathBuf },
    /// List every cartridge in a directory (default: the ROM directory).
    Scan { dir: Option<PathBuf> },
    /// List cartridge patches, optionally only those for one cart.
    Patches {
        cart: Option<PathBuf>,
        /// Also list the patches in this definition file (repeatable).
        #[arg(long = "patch-defs", value_name = "FILE")]
        defs: Vec<PathBuf>,
    },
    /// List built-in RAM-freeze cheats, optionally only those for one cart.
    Cheats { cart: Option<PathBuf> },
    /// Linear disassembly of ROM bytes.
    Disasm(cmd::disasm::DisasmArgs),
    /// Run headless for a number of frames.
    Run(cmd::run::RunArgs),
    /// Run scenario files (tests/scenarios/*.toml) and report one line each.
    Check {
        /// Scenario names or .toml paths. Defaults to every scenario.
        scenarios: Vec<String>,
        /// Record the current framebuffer hash into every checkpoint.
        #[arg(long)]
        bless: bool,
        /// Where failure screenshots are written.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// Scenarios to run at once (default: one per CPU thread).
        #[arg(long)]
        jobs: Option<usize>,
        /// Build and restore every fixture (tests/fixtures/*.toml), or the
        /// named ones, instead of running scenarios, so fixtures no scenario
        /// uses are checked too.
        #[arg(long)]
        fixtures: bool,
        /// Leave out scenarios marked `slow = true` (when no names are given).
        /// quickcheck uses this; fullcheck runs them all.
        #[arg(long)]
        skip_slow: bool,
    },
    /// Boot every cartridge in the ROM dir and report one row each. With a
    /// baseline (tests/smoke-baseline.tsv) only changed carts are printed.
    Smoke {
        /// Frames to run each cart.
        #[arg(long, default_value_t = 4000)]
        frames: u64,
        /// Scripted input, as for `run`. Default when no --press/--tap: tap the
        /// cartridge icon at frame 1200, then press A every 300 frames from 2100.
        #[arg(long, value_parser = parse_press)]
        press: Vec<Press>,
        /// Scripted stylus taps, as for `run`.
        #[arg(long, value_parser = parse_tap)]
        tap: Vec<Tap>,
        /// Write the results as the new baseline.
        #[arg(long)]
        bless: bool,
        /// Print every cart, not only those that changed.
        #[arg(long)]
        all: bool,
        /// Write a PNG contact sheet of every cart's final frame.
        #[arg(long, value_name = "FILE")]
        sheet: Option<PathBuf>,
        /// Columns in the --sheet grid.
        #[arg(long, default_value_t = 5)]
        cols: usize,
        /// Carts to run in parallel (default: CPU count).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Profile sound-register writes and channel use while running a cartridge.
    AudioProfile(cmd::audio_profile::AudioProfileArgs),
    /// Print one line per executed instruction (state after execution).
    Trace(cmd::trace::TraceArgs),
    /// Validate a save state file and show what it needs and contains.
    State { file: PathBuf },
    /// Dump a memory region after an optional frame run or save-state restore.
    Dump(cmd::dump::DumpArgs),
    /// Record selected on-chip RAM at each display-page flip.
    RamTrace(cmd::ram_trace::RamTraceArgs),
    /// Report which kernel (external BIOS) code runs and how carts enter and leave it.
    Coverage(cmd::coverage::CoverageArgs),
    /// Profile where the emulated CPU spends its cycles (routines, interrupts, hot spots).
    Profile(cmd::profile::ProfileArgs),
}

fn main() -> ExitCode {
    let mut cli = Cli::parse();
    if cli.roms.is_none() {
        cli.roms = gc_core::bios::default_rom_dir();
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> AnyResult<()> {
    let roms = &cli.roms;
    match cli.cmd {
        Cmd::Bios => cmd::info::bios(roms),
        Cmd::Info { cart } => cmd::info::info(&cart),
        Cmd::Scan { dir } => cmd::info::scan(roms, dir),
        Cmd::Patches { cart, defs } => cmd::info::patches(cart.as_deref(), &args::load_patch_defs(&defs)?),
        Cmd::Cheats { cart } => cmd::info::cheats(cart.as_deref()),
        Cmd::State { file } => cmd::info::state(roms, &file),
        Cmd::Disasm(args) => cmd::disasm::run(roms, args),
        Cmd::Run(args) => cmd::run::run(roms, args),
        Cmd::AudioProfile(args) => cmd::audio_profile::run(roms, args),
        Cmd::Trace(args) => cmd::trace::run(roms, args),
        Cmd::Dump(args) => cmd::dump::run(roms, args),
        Cmd::RamTrace(args) => cmd::ram_trace::run(roms, args),
        Cmd::Coverage(args) => cmd::coverage::run(roms, args),
        Cmd::Profile(args) => cmd::profile::run(roms, args),
        Cmd::Check {
            scenarios,
            bless,
            out,
            jobs,
            fixtures,
            skip_slow,
        } => cmd::check::run(roms, &scenarios, bless, out, jobs, fixtures, skip_slow),
        Cmd::Smoke {
            frames,
            press,
            tap,
            bless,
            all,
            sheet,
            cols,
            jobs,
        } => {
            let (press, tap) = if press.is_empty() && tap.is_empty() {
                cmd::smoke::default_input(frames)
            } else {
                (press, tap)
            };
            cmd::smoke::run(
                roms,
                cmd::smoke::Options {
                    frames,
                    press,
                    tap,
                    bless,
                    all,
                    sheet,
                    cols,
                    jobs,
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn state_options_parse_on_run_and_trace() {
        let cli = Cli::try_parse_from([
            "gc-cli",
            "run",
            "--load-state",
            "a.gcs",
            "--save-state",
            "b.gcs",
        ])
        .unwrap();
        let Cmd::Run(args) = cli.cmd else {
            panic!("expected run");
        };
        assert_eq!(args.state.load_state.as_deref(), Some(Path::new("a.gcs")));
        assert_eq!(args.state.save_state.as_deref(), Some(Path::new("b.gcs")));
        assert!(Cli::try_parse_from(["gc-cli", "trace", "--load-state", "a.gcs"]).is_ok());
        assert!(Cli::try_parse_from(["gc-cli", "state", "a.gcs"]).is_ok());
    }

    #[test]
    fn dump_command_parses_regions_and_frame_options() {
        assert!(
            Cli::try_parse_from([
                "gc-cli",
                "dump",
                "--region",
                "vram",
                "--offset",
                "10",
                "--count",
                "32",
                "--frames",
                "4",
                "--cart2",
                "second.tgc"
            ])
            .is_ok()
        );
        assert!(Cli::try_parse_from(["gc-cli", "dump", "--region", "unknown"]).is_err());
    }

    #[test]
    fn ram_trace_command_accepts_state_and_scripted_input() {
        assert!(
            Cli::try_parse_from([
                "gc-cli",
                "ram-trace",
                "--cart",
                "sonic.tgc",
                "--load-state",
                "gameplay.gcs",
                "--addresses",
                "E1-EF,FC-FF",
                "--press",
                "10:right:30",
                "--out",
                "trace.csv",
            ])
            .is_ok()
        );
    }

    #[test]
    fn audio_profile_command_parses_scene_inputs() {
        let cli = Cli::try_parse_from([
            "gc-cli",
            "audio-profile",
            "--cart",
            "game.tgc",
            "--frames",
            "2400",
            "--from-frame",
            "1200",
            "--tap",
            "1200:30:40:60",
            "--press",
            "1800:a:5",
        ])
        .unwrap();
        let Cmd::AudioProfile(args) = cli.cmd else {
            panic!("expected audio-profile");
        };
        assert_eq!(args.cart, Some(PathBuf::from("game.tgc")));
        assert_eq!(args.frames, 2400);
        assert_eq!(args.from_frame, 1200);
        assert_eq!(args.press.len(), 1);
        assert_eq!(args.tap.len(), 1);
    }

    #[test]
    fn audio_profile_takes_a_fixture_without_a_cart() {
        let cli =
            Cli::try_parse_from(["gc-cli", "audio-profile", "--fixture", "mkt-street"]).unwrap();
        let Cmd::AudioProfile(args) = cli.cmd else {
            panic!("expected audio-profile");
        };
        assert_eq!(args.cart, None);
        assert_eq!(args.state.fixture.as_deref(), Some("mkt-street"));
    }
}
