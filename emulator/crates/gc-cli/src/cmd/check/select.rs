//! Which scenarios `check` runs, and the ROM folder each one runs on.
//!
//! A plain `check` leaves out what this machine cannot run and says so: slow
//! scenarios with `--skip-slow`, colour-pack scenarios without the colour
//! packs folder, and every scenario that needs the console's BIOS dumps when
//! no ROM folder is configured. `open_bios = true` scenarios run on the repository's
//! `demo/` folder (the COMplete open BIOS and the studio's demo cart), so a clone
//! without ROMs still checks something real. Scenarios named on the command
//! line always run, so they report why they cannot.

use std::fs;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, Table};

use super::{flag, workspace_root};
use crate::args::AnyResult;

pub(super) struct Selection {
    pub files: Vec<PathBuf>,
    /// What was left out and why, such as "3 slow skipped".
    pub notes: Vec<String>,
}

pub(super) fn scenarios(
    dir: &Path,
    names: &[String],
    skip_slow: bool,
    roms: &Option<PathBuf>,
) -> AnyResult<Selection> {
    if !names.is_empty() {
        let files = names
            .iter()
            .map(|n| {
                if n.ends_with(".toml") {
                    PathBuf::from(n)
                } else {
                    dir.join(format!("{n}.toml"))
                }
            })
            .collect();
        return Ok(Selection {
            files,
            notes: Vec::new(),
        });
    }
    let mut files = toml_files(dir)?;
    let mut notes = Vec::new();
    let mut leave_out = |files: &mut Vec<PathBuf>, out: &dyn Fn(&Path) -> bool, why: &str| {
        let before = files.len();
        files.retain(|path| !out(path));
        let n = before - files.len();
        if n > 0 {
            notes.push(format!("{n} {why}"));
        }
    };
    if skip_slow {
        leave_out(&mut files, &is_slow, "slow skipped");
    }
    if gc_host::colour_pack::default_pack_dir().is_none() {
        leave_out(&mut files, &needs_pack, "skipped: no colour packs folder");
    }
    // Only when no ROM folder is configured at all: a configured folder
    // without a BIOS (a typo, a damaged dump) fails loudly instead.
    if roms.is_none() {
        leave_out(
            &mut files,
            &needs_dumps,
            "skipped: no ROM folder (set GC_ROM_DIR)",
        );
    }
    Ok(Selection { files, notes })
}

/// The ROM folder a scenario runs on: the repository's `demo/` folder for
/// `open_bios = true`, otherwise the one given to `check`.
pub(super) fn scenario_roms(roms: &Option<PathBuf>, top: &Table) -> AnyResult<Option<PathBuf>> {
    if !flag(top, "open_bios")? {
        return Ok(roms.clone());
    }
    if top.contains_key("fixture") {
        return Err(
            "`open_bios` scenarios cannot use a fixture (fixtures boot the BIOS dumps)".into(),
        );
    }
    Ok(Some(open_bios_dir()))
}

/// The open BIOS images, with the demo cart in `carts/`.
pub(super) fn open_bios_dir() -> PathBuf {
    workspace_root().join("demo")
}

/// Whether a scenario is marked `slow = true`: one that `check --skip-slow`
/// (quickcheck after every turn) leaves to fullcheck, because its fixture
/// chain or CPU speed makes it cost a minute or more when fixtures are cold.
/// A file that cannot be read or parsed counts as not slow, so it runs and
/// reports its error; likewise for the other filters.
fn is_slow(path: &Path) -> bool {
    scenario_doc(path)
        .and_then(|doc| doc.get("slow").and_then(Item::as_bool))
        .unwrap_or(false)
}

/// Whether a scenario names a `colour_pack`, so it needs the colour packs
/// folder (see [`gc_host::colour_pack::default_pack_dir`]).
fn needs_pack(path: &Path) -> bool {
    scenario_doc(path).is_some_and(|doc| doc.contains_key("colour_pack"))
}

/// Whether a scenario needs the console's BIOS dumps: every one but
/// `open_bios = true`.
fn needs_dumps(path: &Path) -> bool {
    scenario_doc(path).is_some_and(|doc| doc.get("open_bios").and_then(Item::as_bool) != Some(true))
}

fn scenario_doc(path: &Path) -> Option<DocumentMut> {
    fs::read_to_string(path).ok()?.parse().ok()
}

/// The `.toml` files in `dir`, sorted.
pub(super) fn toml_files(dir: &Path) -> AnyResult<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    v.sort();
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(files: &[PathBuf]) -> Vec<String> {
        files
            .iter()
            .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn without_a_rom_folder_only_open_bios_scenarios_run() {
        let dir = std::env::temp_dir().join(format!("gc-check-select-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("dumps.toml"), "cart = \"x.tgc\"\n").unwrap();
        fs::write(dir.join("open.toml"), "open_bios = true\n").unwrap();
        fs::write(dir.join("open-slow.toml"), "open_bios = true\nslow = true\n").unwrap();
        fs::write(dir.join("broken.toml"), "not toml [").unwrap();

        // No ROM folder: the dumps scenario is left out; a broken file still
        // runs, to report its error.
        let none = scenarios(&dir, &[], true, &None).unwrap();
        assert_eq!(names(&none.files), ["broken", "open"]);
        assert_eq!(
            none.notes,
            ["1 slow skipped", "1 skipped: no ROM folder (set GC_ROM_DIR)"]
        );

        // A configured folder, even one without a BIOS, runs everything.
        let some = scenarios(&dir, &[], false, &Some(dir.join("missing"))).unwrap();
        assert_eq!(names(&some.files), ["broken", "dumps", "open-slow", "open"]);
        assert!(some.notes.is_empty());

        // Named scenarios always run.
        let named = scenarios(&dir, &["dumps".to_owned()], true, &None).unwrap();
        assert_eq!(names(&named.files), ["dumps"]);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn open_bios_runs_on_the_demo_folder_and_takes_no_fixture() {
        let table = |text: &str| text.parse::<DocumentMut>().unwrap().as_table().clone();
        let roms = Some(PathBuf::from("Roms"));
        assert_eq!(scenario_roms(&roms, &table("cart = \"a.tgc\"")).unwrap(), roms);
        assert_eq!(
            scenario_roms(&roms, &table("open_bios = true")).unwrap(),
            Some(open_bios_dir())
        );
        let error = scenario_roms(&roms, &table("open_bios = true\nfixture = \"f\""));
        assert!(error.unwrap_err().to_string().contains("fixture"));
    }
}
