//! `gc-cli check`: runs scenario files and prints one line per scenario.
//!
//! A scenario is a TOML file describing how to boot, what input to script and
//! what must hold at chosen frames. See `tests/scenarios/README.md`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gc_core::crc32::crc32;
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::{StopReason, System};
use gc_host::png;
use toml_edit::{DocumentMut, Item, Table};

use crate::QUIET;
use crate::args::{
    AnyResult, PatchArgs, Press, StateArgs, Tap, TypeText, parse_hex_bytes, parse_link_send,
    parse_overclock, parse_press, parse_tap, parse_type,
};
use crate::harness::{
    ModemHost, ScriptedTyping, apply_input, apply_link, rom_dir,
    start_system_with_carts,
};

mod select;
use select::toml_files;

const TOP_KEYS: &[&str] = &[
    "description",
    "fixture",
    "cart",
    "cart2",
    "load_state",
    "frames",
    "press",
    "tap",
    "type",
    "link_send",
    "modem",
    "patches",
    "no_patches",
    "patch_defs",
    "cheats",
    "overclock",
    "dma_timing",
    "mame_irq",
    "direct_launch",
    "blit_irq_loss",
    "bios_colour",
    "bios_color", // the earlier spelling, still accepted
    "colour_pack",
    "slow",
    "open_bios",
    "check",
];
/// Keys that configure the machine itself; a fixture supplies these.
/// `cheats` is not one: cheats are not saved in states, so a scenario can
/// add some to the fixture's.
const MACHINE_KEYS: &[&str] = &[
    "cart",
    "cart2",
    "load_state",
    "patches",
    "no_patches",
    "patch_defs",
    "overclock",
    "dma_timing",
    "mame_irq",
    "direct_launch",
    "blit_irq_loss",
];
const CHECK_KEYS: &[&str] = &[
    "frame",
    "hash",
    "rgba_hash",
    "ram",
    "not_blank",
    "moving",
    "link_sent",
];

/// Shows `path` relative to the workspace root when it lies inside it.
fn short(path: &Path) -> String {
    let root = workspace_root();
    path.strip_prefix(&root)
        .unwrap_or(path)
        .display()
        .to_string()
        .replace('\\', "/")
}

pub(crate) fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[derive(clap::Args)]
pub struct CheckArgs {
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
    /// Take scenarios from this folder instead of tests/scenarios, such as
    /// the colour packs repository's. Fixtures still come from tests/fixtures.
    #[arg(long, value_name = "DIR", conflicts_with = "fixtures")]
    dir: Option<PathBuf>,
}

pub fn run(roms: &Option<PathBuf>, args: CheckArgs) -> AnyResult<()> {
    let CheckArgs {
        scenarios: names,
        bless,
        out,
        jobs,
        fixtures,
        skip_slow,
        dir,
    } = args;
    QUIET.store(true, Ordering::Relaxed);
    if roms.is_some() {
        crate::harness::rom_dir(roms)?;
    }
    let out = out.unwrap_or_else(|| workspace_root().join("target/check"));
    if fixtures {
        return run_fixtures(roms, &names, bless, &out, jobs);
    }
    let dir = dir.unwrap_or_else(|| workspace_root().join("tests/scenarios"));
    let select::Selection { files, notes } = select::scenarios(&dir, &names, skip_slow, roms)?;
    if files.is_empty() {
        if notes.is_empty() {
            return Err(format!("no scenarios in {}", dir.display()).into());
        }
        // Every scenario needs something this machine lacks (a `--dir`
        // folder of pack scenarios without ROMs): a skip, as `smoke` does.
        println!("none run ({})", notes.join(", "));
        return Ok(());
    }
    let names: Vec<String> = files
        .iter()
        .map(|p| {
            p.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let failed = run_pool(&names, &times_file("scenarios"), jobs, |i| {
        check_line(roms, &files[i], bless, &out)
    });
    if failed > 0 {
        return Err(format!("{failed} of {} scenarios failed", files.len()).into());
    }
    if files.len() > 1 || !notes.is_empty() {
        let notes = if notes.is_empty() {
            String::new()
        } else {
            format!(" ({})", notes.join(", "))
        };
        println!("all {} passed{notes}", files.len());
    }
    Ok(())
}

/// `check --fixtures`: builds every fixture (or the named ones) that is not
/// cached for this binary yet, restores each and checks its `[end]` table
/// against the restored state, so a fixture that no scenario uses still fails
/// loudly when the game no longer ends up where it should. With `bless`, the
/// end frame's hash is recorded instead. Either way the end frames are written
/// as one contact sheet, `<out>/fixtures.png`, in the order the lines print.
fn run_fixtures(
    roms: &Option<PathBuf>,
    names: &[String],
    bless: bool,
    out: &Path,
    jobs: Option<usize>,
) -> AnyResult<()> {
    let names: Vec<String> = if names.is_empty() {
        toml_files(&workspace_root().join("tests/fixtures"))?
            .iter()
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect()
    } else {
        names.iter().map(|n| n.trim_end_matches(".toml").to_owned()).collect()
    };
    if names.is_empty() {
        return Err("no fixtures in tests/fixtures".into());
    }
    let frames: Mutex<Vec<Option<Vec<u8>>>> = Mutex::new(vec![None; names.len()]);
    let failed = run_pool(&names, &times_file("fixtures"), jobs, |i| {
        let (line, passed, rgba) = fixture_line(roms, &names[i], bless, out);
        frames.lock().unwrap_or_else(|e| e.into_inner())[i] = rgba;
        (line, passed)
    });
    // Fixtures that did not restore get a black tile, so the sheet's order
    // still matches the printed lines.
    let black = vec![0u8; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
    let frames = frames.into_inner().unwrap_or_else(|e| e.into_inner());
    let tiles: Vec<&[u8]> = frames
        .iter()
        .map(|f| f.as_deref().unwrap_or(&black))
        .collect();
    let (w, h, sheet) = png::contact_sheet(SCREEN_WIDTH, SCREEN_HEIGHT, 8, &tiles, [255, 0, 255]);
    fs::create_dir_all(out)?;
    let sheet_path = out.join("fixtures.png");
    fs::write(&sheet_path, png::encode_rgba(w, h, &sheet))?;
    println!(
        "end frames: {} (8 per row, in line order)",
        short(&sheet_path)
    );
    if failed > 0 {
        return Err(format!("{failed} of {} fixtures failed", names.len()).into());
    }
    if names.len() > 1 {
        println!("all {} fixtures passed", names.len());
    }
    Ok(())
}

/// What a fixture's `[end]` table asserts about its end state.
pub(crate) const END_KEYS: &[&str] = &["hash", "ram", "not_blank"];

/// Builds (if needed) and restores one fixture and checks (or with `bless`,
/// records) its `[end]` table. Returns the result line, whether it passed and
/// the end frame.
fn fixture_line(
    roms: &Option<PathBuf>,
    name: &str,
    bless: bool,
    out: &Path,
) -> (String, bool, Option<Vec<u8>>) {
    let t = Instant::now();
    let restored = crate::fixture::prepare(roms, name).and_then(|setup| {
        start_system_with_carts(roms, [setup.cart, setup.cart2], &setup.state).map(|(sys, _)| sys)
    });
    let sys = match restored {
        Ok(sys) => sys,
        Err(e) => return (format!("ERR  {name}  {e}"), false, None),
    };
    let rgba = sys.framebuffer_rgba();
    let result = fixture_end(name, &sys, bless).and_then(|(errs, blessed)| {
        if errs.is_empty() {
            return Ok(format!(
                "PASS {name}  {:.1}s{}",
                t.elapsed().as_secs_f32(),
                if blessed { " (blessed)" } else { "" }
            ));
        }
        fs::create_dir_all(out)?;
        let shot = out.join(format!("fixture_{name}.png"));
        fs::write(&shot, png::encode_rgba(SCREEN_WIDTH, SCREEN_HEIGHT, &rgba))?;
        Err(format!("{} -> {}", errs.join(", "), short(&shot)).into())
    });
    match result {
        Ok(line) => (line, true, Some(rgba)),
        Err(e) => (format!("FAIL {name}  {e}"), false, Some(rgba)),
    }
}

/// Checks a restored fixture against its `[end]` table, or with `bless`
/// writes the end frame's hash into it. Returns the failures and whether the
/// file was changed. Blessing records only the hash: the table's `ram` and
/// `not_blank` checks must still pass, or nothing is written.
fn fixture_end(name: &str, sys: &gc_core::System, bless: bool) -> AnyResult<(Vec<String>, bool)> {
    let path = crate::fixture::file(name);
    let mut doc: DocumentMut = fs::read_to_string(&path)?.parse()?;
    let fb = &sys.framebuffer()[..];
    let crc = crc32(fb);
    let (hash, checks_more, mut errs) = match doc.get("end") {
        Some(end) => end_checks(end.as_table().ok_or("`end` must be a table")?, sys)?,
        None if bless => (None, false, Vec::new()),
        None => {
            return Ok((
                vec!["no [end] check; run check --fixtures --bless".into()],
                false,
            ));
        }
    };
    if bless {
        if !errs.is_empty() {
            errs.push("not blessed: fix the failures above first".into());
            return Ok((errs, false));
        }
        let new = format!("{crc:08X}");
        if doc.get("end").is_none() {
            doc["end"] = toml_edit::table();
        }
        let end = doc["end"].as_table_mut().ok_or("`end` must be a table")?;
        if end.get("hash").and_then(Item::as_str) == Some(new.as_str()) {
            return Ok((Vec::new(), false));
        }
        end["hash"] = toml_edit::value(new);
        // Write and rename, so a parallel job reading this file as a parent
        // fixture never sees half of it.
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, doc.to_string())?;
        fs::rename(&tmp, &path)?;
        return Ok((Vec::new(), true));
    }
    match hash {
        Some(h) if h != crc => errs.push(format!("end hash {crc:08X} != {h:08X}")),
        None if !checks_more => {
            errs.push("[end] checks nothing; run check --fixtures --bless".into());
        }
        _ => {}
    }
    Ok((errs, false))
}

/// Runs an `[end]` table's RAM and blank-screen checks. Returns its expected
/// hash, if any, whether it has checks besides the hash, and the failures.
fn end_checks(
    end: &toml_edit::Table,
    sys: &gc_core::System,
) -> AnyResult<(Option<u32>, bool, Vec<String>)> {
    reject_unknown(end, END_KEYS, "[end]")?;
    let hash = hex_hash(end, "hash")?;
    let ram: Vec<(u16, u8)> = strings(end, "ram")?
        .iter()
        .map(|s| parse_ram(s))
        .collect::<AnyResult<_>>()?;
    let not_blank = flag(end, "not_blank")?;
    let checks_more = !ram.is_empty() || not_blank;
    let mut errs = Vec::new();
    for (a, v) in ram {
        let got = sys.peek(a);
        if got != v {
            errs.push(format!("[{a:04X}]={got:02X} want {v:02X}"));
        }
    }
    let fb = &sys.framebuffer()[..];
    if not_blank && fb.iter().all(|&p| p == fb[0]) {
        errs.push("blank screen".into());
    }
    Ok((hash, checks_more, errs))
}

/// Where `check` keeps the longest time each scenario or fixture has taken.
/// It is per checkout and not tied to `--out`, so scheduling stays the same
/// whatever the screenshot folder.
fn times_file(kind: &str) -> PathBuf {
    workspace_root().join(format!("target/check-times-{kind}.tsv"))
}

/// Reads a `name<TAB>seconds` file of the longest time each job has taken.
fn read_times(path: &Path) -> HashMap<String, f32> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (name, secs) = line.split_once('\t')?;
            Some((name.to_owned(), secs.parse().ok()?))
        })
        .collect()
}

/// Job indices, longest recorded time first; jobs with no record (new ones)
/// count as longest. Ties keep name order.
fn longest_first(names: &[String], times: &HashMap<String, f32>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..names.len()).collect();
    let time = |i: usize| times.get(&names[i]).copied().unwrap_or(f32::INFINITY);
    order.sort_by(|&a, &b| time(b).total_cmp(&time(a)));
    order
}

/// Runs `job(i)` for each of `names` on a worker pool of `jobs` threads
/// (default: one per CPU thread) and prints each job's line in name order: a
/// finished line is held until every line before it has printed. Returns how
/// many jobs failed. Jobs must share no state; scenarios and fixtures each
/// build their own machine and `PatchSet`, and fixtures lock while they build.
///
/// Jobs start longest first, by the longest time each has taken in earlier
/// runs (kept in `times_file`), so a long job does not start last and finish
/// after everything else. The longest time is kept rather than the latest,
/// because a job that restores a cached fixture is quick only until the next
/// rebuild empties the cache.
fn run_pool(
    names: &[String],
    times_file: &Path,
    jobs: Option<usize>,
    job: impl Fn(usize) -> (String, bool) + Sync,
) -> usize {
    let count = names.len();
    let mut times = read_times(times_file);
    let order = longest_first(names, &times);
    let jobs = jobs
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()))
        .clamp(1, count.max(1));
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let took: Mutex<Vec<Option<f32>>> = Mutex::new(vec![None; count]);
    // (lines finished but not yet printed, index of the next line to print)
    let pending: Mutex<(Vec<Option<String>>, usize)> = Mutex::new((vec![None; count], 0));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let t = Instant::now();
                    let (line, passed) = job(i);
                    took.lock().unwrap_or_else(|e| e.into_inner())[i] =
                        Some(t.elapsed().as_secs_f32());
                    if !passed {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                    let mut guard = pending.lock().unwrap_or_else(|e| e.into_inner());
                    let (lines, printed) = &mut *guard;
                    lines[i] = Some(line);
                    while let Some(line) = lines.get_mut(*printed).and_then(Option::take) {
                        println!("{line}");
                        *printed += 1;
                    }
                }
            });
        }
    });
    let took = took.into_inner().unwrap_or_else(|e| e.into_inner());
    // Merge into the file as it is now, not as it was at the start: another
    // `check` (quickcheck, an agent's copy of gc-cli) may have written it
    // meanwhile. Only a scheduling hint, so a failed write is ignored.
    times.extend(read_times(times_file));
    for (name, secs) in names.iter().zip(took) {
        if let Some(secs) = secs {
            let best = times.entry(name.clone()).or_insert(0.0);
            *best = best.max(secs);
        }
    }
    write_times(times_file, &times);
    failed.into_inner()
}

/// Writes the times file through a per-process temporary file and a rename,
/// so a `check` running at the same time never reads it half written.
fn write_times(path: &Path, times: &HashMap<String, f32>) {
    let mut lines: Vec<String> = times.iter().map(|(n, s)| format!("{n}\t{s:.1}")).collect();
    lines.sort();
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let tmp = path.with_extension(format!("tsv.{}.tmp", std::process::id()));
    if fs::write(&tmp, lines.join("\n") + "\n").is_ok() && fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

/// Runs one scenario; returns its result line and whether it passed.
fn check_line(roms: &Option<PathBuf>, path: &Path, bless: bool, out: &Path) -> (String, bool) {
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let t = Instant::now();
    match run_one(roms, path, &name, bless, out) {
        Ok(r) if r.failures.is_empty() => (
            format!(
                "PASS {name}  {}f {} checks {:.1}s{}",
                r.frames,
                r.checks,
                t.elapsed().as_secs_f32(),
                if r.blessed { " (blessed)" } else { "" }
            ),
            true,
        ),
        Ok(r) => (format!("FAIL {name}  {}", r.failures.join("; ")), false),
        Err(e) => (format!("ERR  {name}  {e}"), false),
    }
}

struct Check {
    frame: u64,
    hash: Option<u32>,
    /// CRC32 of the presented RGBA frame (colour effects included). Opt-in:
    /// `--bless` only updates it where the key already exists.
    rgba_hash: Option<u32>,
    ram: Vec<(u16, u8)>,
    not_blank: bool,
    moving: Option<u64>,
    /// Every byte the console has sent over the link port so far.
    link_sent: Option<Vec<u8>>,
}

impl Check {
    /// Whether the check can fail; one with only a frame (a new, unblessed
    /// check) would otherwise pass silently.
    fn asserts_anything(&self) -> bool {
        self.hash.is_some()
            || self.rgba_hash.is_some()
            || !self.ram.is_empty()
            || self.not_blank
            || self.moving.is_some()
            || self.link_sent.is_some()
    }
}

struct Report {
    frames: u64,
    checks: usize,
    failures: Vec<String>,
    blessed: bool,
}

pub(crate) fn strings(t: &Table, key: &str) -> AnyResult<Vec<String>> {
    let Some(item) = t.get(key) else {
        return Ok(Vec::new());
    };
    let arr = item
        .as_array()
        .ok_or_else(|| format!("`{key}` must be an array of strings"))?;
    arr.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("`{key}` must be an array of strings").into())
        })
        .collect()
}

fn flag(t: &Table, key: &str) -> AnyResult<bool> {
    match t.get(key) {
        None => Ok(false),
        Some(i) => i
            .as_bool()
            .ok_or_else(|| format!("`{key}` must be true or false").into()),
    }
}

pub(crate) fn uint(t: &Table, key: &str) -> AnyResult<Option<u64>> {
    match t.get(key) {
        None => Ok(None),
        Some(i) => match i.as_integer() {
            Some(n) if n >= 0 => Ok(Some(n as u64)),
            _ => Err(format!("`{key}` must be a non-negative integer").into()),
        },
    }
}

pub(crate) fn reject_unknown(t: &Table, allowed: &[&str], what: &str) -> AnyResult<()> {
    for (k, _) in t.iter() {
        if !allowed.contains(&k) {
            return Err(
                format!("unknown {what} key `{k}` (allowed: {})", allowed.join(", ")).into(),
            );
        }
    }
    Ok(())
}

fn parse_ram(s: &str) -> AnyResult<(u16, u8)> {
    let err = || format!("ram entry `{s}` must be ADDR=VALUE in hex, e.g. E1=05");
    let (a, v) = s.split_once('=').ok_or_else(err)?;
    let a = u16::from_str_radix(a.trim(), 16).map_err(|_| err())?;
    let v = u8::from_str_radix(v.trim(), 16).map_err(|_| err())?;
    Ok((a, v))
}

fn hex_hash(t: &Table, key: &str) -> AnyResult<Option<u32>> {
    let Some(i) = t.get(key) else {
        return Ok(None);
    };
    let s = i
        .as_str()
        .ok_or_else(|| format!("`{key}` must be a hex string"))?;
    Ok(Some(
        u32::from_str_radix(s, 16).map_err(|_| format!("bad {key} `{s}`"))?,
    ))
}

fn parse_check(t: &Table) -> AnyResult<Check> {
    reject_unknown(t, CHECK_KEYS, "[[check]]")?;
    let frame = uint(t, "frame")?
        .filter(|&f| f > 0)
        .ok_or("[[check]] needs `frame` >= 1")?;
    Ok(Check {
        frame,
        hash: hex_hash(t, "hash")?,
        rgba_hash: hex_hash(t, "rgba_hash")?,
        ram: strings(t, "ram")?
            .iter()
            .map(|s| parse_ram(s))
            .collect::<AnyResult<_>>()?,
        not_blank: flag(t, "not_blank")?,
        moving: uint(t, "moving")?,
        link_sent: t
            .get("link_sent")
            .map(|i| {
                i.as_str()
                    .ok_or("`link_sent` must be a string")
                    .and_then(|s| match s.trim() {
                        "" => Ok(Vec::new()),
                        s => parse_hex_bytes(s).map_err(|_| "`link_sent` must be hex bytes"),
                    })
            })
            .transpose()?,
    })
}

/// How a scenario or fixture starts: machine configuration plus scripted input.
pub(crate) struct Setup {
    pub cart: Option<PathBuf>,
    pub cart2: Option<PathBuf>,
    pub state: StateArgs,
    pub press: Vec<Press>,
    pub tap: Vec<Tap>,
    pub typing: Vec<TypeText>,
}

pub(crate) fn parse_setup(roms: &Option<PathBuf>, top: &Table, base: &Path) -> AnyResult<Setup> {
    let press = strings(top, "press")?
        .iter()
        .map(|s| parse_press(s))
        .collect::<Result<Vec<_>, _>>()?;
    let tap = strings(top, "tap")?
        .iter()
        .map(|s| parse_tap(s))
        .collect::<Result<Vec<_>, _>>()?;
    let typing = strings(top, "type")?
        .iter()
        .map(|s| parse_type(s))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(item) = top.get("fixture") {
        let name = item.as_str().ok_or("`fixture` must be a string")?;
        if let Some(k) = MACHINE_KEYS.iter().find(|k| top.contains_key(k)) {
            return Err(format!("`{k}` comes from fixture `{name}`; remove one of them").into());
        }
        let mut state = StateArgs::plain();
        state.fixture = Some(name.to_owned());
        state.cheats = strings(top, "cheats")?;
        return Ok(Setup {
            cart: None,
            cart2: None,
            state,
            press,
            tap,
            typing,
        });
    }
    let rom = |key: &str| -> AnyResult<Option<PathBuf>> {
        top.get(key)
            .map(|i| {
                i.as_str()
                    .ok_or_else(|| format!("`{key}` must be a string").into())
                    .and_then(|c| crate::roms::resolve(rom_dir(roms)?, c))
            })
            .transpose()
    };
    let cart = rom("cart")?;
    let cart2 = rom("cart2")?;
    let state = StateArgs {
        load_state: top
            .get("load_state")
            .and_then(Item::as_str)
            .map(|s| base.join(s)),
        save_state: None,
        patches: PatchArgs {
            enable: strings(top, "patches")?,
            disable: strings(top, "no_patches")?,
            files: Vec::new(),
            defs: strings(top, "patch_defs")?
                .into_iter()
                .map(|f| base.join(f))
                .collect(),
        },
        cheats: strings(top, "cheats")?,
        cheats_file: None,
        overclock: parse_overclock(top.get("overclock").and_then(Item::as_str).unwrap_or("1"))?,
        dma_timing: flag(top, "dma_timing")?,
        mame_irq: flag(top, "mame_irq")?,
        direct_launch: flag(top, "direct_launch")?,
        blit_irq_loss: flag(top, "blit_irq_loss")?,
        fixture: None,
    };
    Ok(Setup {
        cart,
        cart2,
        state,
        press,
        tap,
        typing,
    })
}

/// Installs the scenario's `colour_pack`, a file name in the colour packs
/// folder, if it names one.
fn install_colour_pack(top: &Table, sys: &mut System) -> AnyResult<()> {
    if let Some(item) = top.get("colour_pack") {
        let name = item
            .as_str()
            .ok_or("`colour_pack` must be a file name in the colour packs folder")?;
        let dir = gc_host::colour_pack::default_pack_dir().ok_or(
            "no colour packs folder: clone https://github.com/jonknibbs/COMplete-colour-packs \
             beside this repository or set GC_COLOUR_PACKS",
        )?;
        let path = dir.join(name);
        let pack = gc_host::colour_pack::ColourPack::read_file(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        gc_host::colour_pack::install(sys, Some(pack));
    }
    Ok(())
}

/// What check `ck` finds wrong with the frame, whose framebuffer and RGBA
/// hashes are `c` and `rc`, after the screen stayed the same for `static_for`
/// frames. While blessing, a hash that differs is not wrong.
fn check_errors(
    ck: &Check,
    sys: &System,
    modem: Option<&ModemHost>,
    (c, rc): (u32, u32),
    bless: bool,
    static_for: u64,
) -> Vec<String> {
    let fb = &sys.framebuffer()[..];
    let mut errs = Vec::new();
    if let Some(h) = ck.hash
        && h != c
        && !bless
    {
        errs.push(format!("hash {c:08X} != {h:08X}"));
    }
    if let Some(h) = ck.rgba_hash
        && h != rc
        && !bless
    {
        errs.push(format!("rgba_hash {rc:08X} != {h:08X}"));
    }
    for &(a, v) in &ck.ram {
        let got = sys.peek(a);
        if got != v {
            errs.push(format!("[{a:04X}]={got:02X} want {v:02X}"));
        }
    }
    if let Some(want) = &ck.link_sent {
        let sent = match modem {
            Some(modem) => modem.sent(),
            None => sys.bus().uart().sent(),
        };
        if sent != &want[..] {
            errs.push(format!(
                "link sent [{}] want [{}]",
                gc_core::hex::spaced(sent),
                gc_core::hex::spaced(want)
            ));
        }
    }
    if ck.not_blank && fb.iter().all(|&p| p == fb[0]) {
        errs.push("blank screen".into());
    }
    if !bless && !ck.asserts_anything() {
        errs.push("checks nothing; run --bless to record its hash".into());
    }
    if let Some(n) = ck.moving
        && static_for >= n
    {
        errs.push(format!("screen static for {static_for} frames"));
    }
    errs
}

/// Records each reached check's `hashes` in its table of `doc`, keeping
/// `rgba_hash` only where the check already has one. Returns whether any
/// value changed.
fn bless_hashes(doc: &mut DocumentMut, hashes: &[Option<(u32, u32)>]) -> bool {
    let mut blessed = false;
    let Some(tables) = doc.get_mut("check").and_then(Item::as_array_of_tables_mut) else {
        return false;
    };
    for (t, h) in tables.iter_mut().zip(hashes) {
        let Some((h, rh)) = h else { continue };
        let has_rgba = t.contains_key("rgba_hash");
        let mut set = |key: &str, value: u32| {
            let new = format!("{value:08X}");
            if t.get(key).and_then(Item::as_str) != Some(new.as_str()) {
                t[key] = toml_edit::value(new);
                blessed = true;
            }
        };
        set("hash", *h);
        if has_rgba {
            set("rgba_hash", *rh);
        }
    }
    blessed
}

fn run_one(
    roms: &Option<PathBuf>,
    path: &Path,
    name: &str,
    bless: bool,
    out: &Path,
) -> AnyResult<Report> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", short(path)))?;
    let mut doc: DocumentMut = text.parse()?;
    let top = doc.as_table();
    reject_unknown(top, TOP_KEYS, "top-level")?;
    let roms = &select::scenario_roms(roms, top)?;
    // `slow` is read by `is_slow` before the run; a mistyped value such as
    // "true" would silently keep the scenario in quickcheck.
    flag(top, "slow")?;
    let base = path.parent().unwrap_or(Path::new("."));

    let checks: Vec<Check> = match top.get("check") {
        None => Vec::new(),
        Some(item) => item
            .as_array_of_tables()
            .ok_or("`check` must be [[check]] tables")?
            .iter()
            .map(parse_check)
            .collect::<AnyResult<_>>()?,
    };
    let last_check = checks.iter().map(|c| c.frame).max().unwrap_or(0);
    let frames = uint(top, "frames")?.unwrap_or(last_check);
    if frames == 0 {
        return Err("set `frames` or add a [[check]]".into());
    }
    if last_check > frames {
        return Err(format!("check at frame {last_check} is beyond frames = {frames}").into());
    }

    let Setup {
        cart,
        cart2,
        state,
        press,
        tap,
        typing,
    } = parse_setup(roms, top, base)?;
    let bios_colour = flag(top, "bios_colour")? || flag(top, "bios_color")?;
    let link_send = strings(top, "link_send")?
        .iter()
        .map(|s| parse_link_send(s))
        .collect::<Result<Vec<_>, _>>()?;
    let modem = flag(top, "modem")?;

    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    let mut modem = modem.then(|| ModemHost::plugged_into(&mut sys));
    install_colour_pack(top, &mut sys)?;
    let mut typing = ScriptedTyping::new(&sys, typing)?;
    let mut last_crc = crc32(&sys.framebuffer()[..]);
    let mut last_change = 0u64;
    let mut hashes: Vec<Option<(u32, u32)>> = vec![None; checks.len()];
    let mut failures = Vec::new();
    while sys.frame() - start < frames {
        apply_input(&mut sys, start, &press, &tap);
        typing.apply(&mut sys, start);
        apply_link(&mut sys, start, &link_send);
        let reason = sys.run_frame();
        if let Some(modem) = &mut modem {
            modem.frame_completed(&mut sys);
        }
        let f = sys.frame() - start;
        let fb = &sys.framebuffer()[..];
        let c = crc32(fb);
        if c != last_crc {
            last_crc = c;
            last_change = f;
        }
        if reason != StopReason::Done {
            failures.push(format!("@{f} stopped: {reason:?}"));
            break;
        }
        for (i, ck) in checks.iter().enumerate().filter(|(_, ck)| ck.frame == f) {
            let rgba = sys.framebuffer_rgba_with_bios_colour(bios_colour);
            let rc = crc32(&rgba);
            hashes[i] = Some((c, rc));
            let errs = check_errors(ck, &sys, modem.as_ref(), (c, rc), bless, f - last_change);
            if !errs.is_empty() {
                fs::create_dir_all(out)?;
                let shot = out.join(format!("{name}_{f}.png"));
                fs::write(&shot, png::encode_rgba(SCREEN_WIDTH, SCREEN_HEIGHT, &rgba))?;
                failures.push(format!("@{f} {} -> {}", errs.join(", "), short(&shot)));
            }
        }
    }
    failures.extend(typing.notices.iter().map(|n| format!("typing {n}")));
    for (ck, h) in checks.iter().zip(&hashes) {
        if h.is_none() && failures.is_empty() {
            failures.push(format!("@{} not reached", ck.frame));
        }
    }

    let mut blessed = false;
    // Hashes from a run that failed some other way would record a bad frame
    // as the expected one.
    if bless && !failures.is_empty() {
        failures.push("not blessed: fix the failures above first".into());
    } else if bless {
        blessed = bless_hashes(&mut doc, &hashes);
        if blessed {
            fs::write(path, doc.to_string())?;
        }
    }

    Ok(Report {
        frames,
        checks: checks.len(),
        failures,
        blessed,
    })
}

#[cfg(test)]
mod tests;
