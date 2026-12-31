//! `gc-cli smoke`: boots every cartridge headlessly and reports one row each.
//!
//! With a baseline file (written by `--bless`), only carts whose row changed
//! are printed, so a no-regression run costs a single summary line.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use gc_core::crc32::{Crc32, crc32};
use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};
use gc_core::StopReason;
use gc_host::png;
use gc_host::sound_choice::SoundChoice;

use crate::QUIET;
use crate::args::{AnyResult, Press, StateArgs, Tap, button_from_name};
use crate::harness::{apply_input, rom_dir, start_system};

/// A cart whose screen has not changed for this many frames is STATIC.
const STATIC_FRAMES: u64 = 600;

/// The desktop's Enhanced style, but without mixing samples with music: that
/// option changes the raw mix too, which the `sound` column records as the
/// console plays it.
const ENHANCED: SoundChoice =
    SoundChoice { mix_samples_with_music: false, ..SoundChoice::ENHANCED };

pub struct Options {
    pub frames: u64,
    pub press: Vec<Press>,
    pub tap: Vec<Tap>,
    pub bless: bool,
    pub all: bool,
    pub sheet: Option<PathBuf>,
    pub cols: usize,
    pub jobs: Option<usize>,
}

struct Row {
    name: String,
    status: String,
    distinct: usize,
    last_change: u64,
    hash: u32,
    /// CRC-32 of the raw mix of every frame run. It is all integers, so it
    /// is the same on every host.
    sound: u32,
    /// CRC-32 of the same frames' [`ENHANCED`] speaker signal, left and
    /// right. It is computed in floating point and rounded to integers, so
    /// a different order of the same sums does not normally show.
    enhanced: u32,
    rgba: Vec<u8>,
}

impl Row {
    /// The fields compared against the baseline.
    fn key(&self) -> String {
        format!(
            "{}\t{}\t{:08X}\t{:08X}\t{:08X}",
            self.status, self.distinct, self.hash, self.sound, self.enhanced
        )
    }
}

fn baseline_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/smoke-baseline.tsv")
}

/// Every distinct cartridge in the ROM dir (BIOS images and duplicate dumps skipped).
pub fn carts(dir: &Path) -> AnyResult<Vec<(String, PathBuf)>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for cart in crate::roms::carts(dir)?.iter() {
        if cart.game_id.is_none() || !seen.insert(cart.crc) {
            continue;
        }
        let stem = cart.path.file_stem().unwrap_or_default().to_string_lossy();
        let name = stem.split(" (").next().unwrap_or(&stem).trim().to_owned();
        out.push((name, cart.path.clone(), cart.crc));
    }
    // Two different dumps of one game share a short name: give each its CRC,
    // so neither is compared with the other's baseline row.
    let mut count = HashMap::new();
    for (name, ..) in &out {
        *count.entry(name.clone()).or_insert(0) += 1;
    }
    Ok(out
        .into_iter()
        .map(|(name, p, crc)| {
            let name = if count[&name] > 1 { format!("{name} [{crc:08X}]") } else { name };
            (name, p)
        })
        .collect())
}

/// Default script: tap the cartridge icon, then press A every 300 frames to
/// get past title screens into gameplay.
pub fn default_input(frames: u64) -> (Vec<Press>, Vec<Tap>) {
    let a = button_from_name("a").unwrap();
    let press = (2100..frames)
        .step_by(300)
        .map(|frame| Press {
            frame,
            buttons: a,
            frames: 10,
            every: 0,
            count: 1,
        })
        .collect();
    let tap = vec![Tap {
        frame: 1200,
        x: 30,
        y: 40,
        frames: 60,
    }];
    (press, tap)
}

fn run_cart(roms: &Option<PathBuf>, name: &str, path: &Path, o: &Options) -> Row {
    let fail = |status: String| Row {
        name: name.to_owned(),
        status,
        distinct: 0,
        last_change: 0,
        hash: 0,
        sound: 0,
        enhanced: 0,
        rgba: vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4],
    };
    let state = StateArgs::plain();
    let (mut sys, start) = match start_system(roms, &Some(path.to_owned()), &state) {
        Ok(s) => s,
        Err(e) => return fail(format!("ERR {e}")),
    };
    ENHANCED.apply(sys.audio_mut());
    sys.audio_mut().set_capture(true);
    let mut sound = Crc32::default();
    let mut enhanced = Crc32::default();
    let mut seen = HashSet::new();
    let mut last = crc32(&sys.framebuffer()[..]);
    let mut last_change = 0;
    let mut status = None;
    while sys.frame() - start < o.frames {
        apply_input(&mut sys, start, &o.press, &o.tap);
        let reason = sys.run_frame();
        for (mix, [left, right]) in sys.audio_mut().drain_mix_and_speaker() {
            sound.update(&mix.to_le_bytes());
            enhanced.update(&left.to_le_bytes());
            enhanced.update(&right.to_le_bytes());
        }
        let f = sys.frame() - start;
        let c = crc32(&sys.framebuffer()[..]);
        seen.insert(c);
        if c != last {
            last = c;
            last_change = f;
        }
        if reason != StopReason::Done {
            status = Some(format!("STOP@{f} {reason:?}"));
            break;
        }
    }
    let f = sys.frame() - start;
    let fb = &sys.framebuffer()[..];
    let status = status.unwrap_or_else(|| {
        if fb.iter().all(|&p| p == fb[0]) {
            "BLANK".into()
        } else if f - last_change >= STATIC_FRAMES {
            "STATIC".into()
        } else {
            "OK".into()
        }
    });
    Row {
        name: name.to_owned(),
        status,
        distinct: seen.len(),
        last_change,
        hash: last,
        sound: sound.finish(),
        enhanced: enhanced.finish(),
        rgba: sys.framebuffer_rgba(),
    }
}

/// Runs every cart in `list` on `o.jobs` threads; rows keep the list's order.
fn run_all(roms: &Option<PathBuf>, list: &[(String, PathBuf)], o: &Options) -> AnyResult<Vec<Row>> {
    let jobs = o
        .jobs
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()))
        .clamp(1, list.len());
    let next = AtomicUsize::new(0);
    let rows: Mutex<Vec<Option<Row>>> = Mutex::new((0..list.len()).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((name, path)) = list.get(i) else {
                        break;
                    };
                    let row = run_cart(roms, name, path, o);
                    rows.lock().unwrap()[i] = Some(row);
                }
            });
        }
    });
    Ok(rows.into_inner()?.into_iter().flatten().collect())
}

/// A note for a changed row whose picture is the same as before: a contact
/// sheet shows nothing for it. It also says when the emulated sound is the
/// same too, so only the enhanced rendering changed.
fn sound_only(was: &str, now: &str) -> &'static str {
    let was: Vec<&str> = was.split('\t').collect();
    let now: Vec<&str> = now.split('\t').collect();
    match (&was[..], &now[..]) {
        ([was @ .., _], [now @ .., _]) if was.len() == 4 && was == now => "enhanced sound only, ",
        ([was @ .., _, _], [now @ .., _, _]) if was.len() == 3 && was == now => "sound only, ",
        _ => "",
    }
}

/// Prints the rows that differ from `baseline` (every row with `all`, or
/// when not comparing); returns how many differ.
fn print_rows(rows: &[Row], baseline: &BTreeMap<String, String>, compare: bool, all: bool) -> usize {
    let mut changed = 0;
    let mut printed_header = false;
    for r in rows {
        let was = baseline.get(&r.name);
        let differs = compare && was != Some(&r.key());
        changed += usize::from(differs);
        if all || !compare || differs {
            if !printed_header {
                println!(
                    "{:<14} {:>8} {:>6} {:>8} {:>8} {:>8}  cart",
                    "status", "distinct", "last", "hash", "sound", "enhanced"
                );
                printed_header = true;
            }
            let note = match (differs, was) {
                (true, Some(w)) => format!("  ({}was {})", sound_only(w, &r.key()), w.replace('\t', " ")),
                (true, None) => "  (new)".into(),
                _ => String::new(),
            };
            println!(
                "{:<14} {:>8} {:>6} {:08X} {:08X} {:08X}  {}{note}",
                r.status, r.distinct, r.last_change, r.hash, r.sound, r.enhanced, r.name
            );
        }
    }
    changed
}

pub fn run(roms: &Option<PathBuf>, o: Options) -> AnyResult<()> {
    QUIET.store(true, Ordering::Relaxed);
    let t = Instant::now();
    // A clone with no ROM folder configured has nothing to smoke-test; it
    // says so and passes, as `check` does. A configured folder without carts
    // is still an error.
    if roms.is_none() {
        println!("smoke skipped: no ROM folder (set GC_ROM_DIR)");
        return Ok(());
    }
    let list = carts(rom_dir(roms)?)?;
    if list.is_empty() {
        return Err("no cartridges found".into());
    }
    let rows = run_all(roms, &list, &o)?;

    // First line of the baseline records the run settings it is valid for.
    let settings = format!(
        "# frames={} input={:08X}",
        o.frames,
        crc32(format!("{:?}{:?}", o.press, o.tap).as_bytes())
    );
    let text = fs::read_to_string(baseline_path()).unwrap_or_default();
    let baseline: BTreeMap<String, String> = text
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(n, rest)| (n.to_owned(), rest.to_owned()))
        .collect();
    let same_settings = text.lines().next() == Some(settings.as_str());
    if !baseline.is_empty() && !same_settings && !o.bless {
        println!("baseline was recorded with other --frames/input; not comparing");
    }
    let compare = !baseline.is_empty() && same_settings && !o.bless;

    let mut changed = print_rows(&rows, &baseline, compare, o.all);
    // A baseline cart with no row this run stopped loading (or its ROM went):
    // that is a change too, not a pass.
    if compare {
        for name in baseline.keys().filter(|n| !rows.iter().any(|r| &r.name == *n)) {
            changed += 1;
            println!("{:<14} {:>44}  {name}  (missing)", "MISSING", "");
        }
    }

    if let Some(path) = &o.sheet {
        let tiles: Vec<&[u8]> = rows.iter().map(|r| &r.rgba[..]).collect();
        let (w, h, rgba) =
            png::contact_sheet(SCREEN_WIDTH, SCREEN_HEIGHT, o.cols, &tiles, [255, 0, 255]);
        fs::write(path, png::encode_rgba(w, h, &rgba))?;
        println!(
            "wrote {} ({w}x{h}, {} cols, cart order as listed)",
            path.display(),
            o.cols
        );
    }

    let counts = rows
        .iter()
        .fold(BTreeMap::<&str, usize>::new(), |mut m, r| {
            *m.entry(r.status.split(['@', ' ']).next().unwrap_or(""))
                .or_default() += 1;
            m
        });
    let counts: Vec<String> = counts.iter().map(|(k, v)| format!("{v} {k}")).collect();
    let elapsed = t.elapsed().as_secs_f32();
    if o.bless {
        let text: String = std::iter::once(format!("{settings}\n"))
            .chain(rows.iter().map(|r| format!("{}\t{}\n", r.name, r.key())))
            .collect();
        fs::write(baseline_path(), text)?;
        println!(
            "{} carts ({}) in {elapsed:.1}s; baseline written",
            rows.len(),
            counts.join(", ")
        );
    } else if compare {
        println!(
            "{} carts ({}), {changed} changed vs baseline, in {elapsed:.1}s",
            rows.len(),
            counts.join(", ")
        );
        if changed > 0 {
            let s = if changed == 1 { "" } else { "s" };
            return Err(format!("{changed} cart{s} differ from the smoke baseline").into());
        }
    } else if baseline.is_empty() {
        println!(
            "{} carts ({}) in {elapsed:.1}s; no baseline (use --bless)",
            rows.len(),
            counts.join(", ")
        );
    } else {
        // Nothing was compared, so this run cannot count as a pass.
        println!("{} carts ({}) in {elapsed:.1}s", rows.len(), counts.join(", "));
        return Err("not compared: the baseline was recorded with other --frames/input \
                    (rerun with those, or --bless if the new settings are intended)"
            .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::sound_only;

    #[test]
    fn a_change_of_sound_alone_is_named() {
        let was = "OK\t9\tAA\t11\t55";
        assert_eq!(sound_only(was, "OK\t9\tAA\t22\t66"), "sound only, ");
        assert_eq!(sound_only(was, "OK\t9\tAA\t22\t55"), "sound only, ");
        assert_eq!(sound_only(was, "OK\t9\tAA\t11\t66"), "enhanced sound only, ");
        assert_eq!(sound_only(was, "OK\t9\tBB\t11\t66"), "");
        // A baseline row from before the enhanced column.
        assert_eq!(sound_only("OK\t9\tAA\t11", was), "");
    }
}
