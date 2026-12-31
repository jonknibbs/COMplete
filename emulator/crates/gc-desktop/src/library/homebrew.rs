//! "Get homebrew games": downloads the games in `homebrew.txt` from their
//! latest GitHub releases into the library folder, with their colour packs.
//! It runs on its own thread, only when the player asks. A cartridge or pack
//! is checked before it is written. Only a cartridge with the same header
//! title is ever replaced, and a copy of it is kept beside the new one.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui;
use gc_core::Cart;
use gc_core::cart::CART_SPACE;
use gc_host::colour_pack::{ColourPack, MAX_PACK_FILE};

use crate::net::{self, REPOSITORY};
use crate::settings::{DesktopSettings, write_atomic};

/// The list as it was when this build was made.
const BUILT_IN_LIST: &str = include_str!("../../../../homebrew.txt");
/// Largest list read, in bytes, and most games taken from it.
const MAX_LIST: u64 = 64 << 10;
const MAX_GAMES: usize = 100;
/// How long one file may take.
const TIMEOUT: Duration = Duration::from_secs(120);

/// One game in the list.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Game {
    /// Its name, and its file name in the library folder without `.tgc`.
    title: String,
    /// Its repository, of the owner of COMplete's.
    repository: String,
    cart: String,
    pack: Option<String>,
}

impl Game {
    /// Reads `title | repository | cartridge | pack`, the pack optional.
    /// `None` when a field is missing or could reach outside its folder or
    /// repository.
    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        let (title, repository, cart, pack) = match fields[..] {
            [title, repository, cart] => (title, repository, cart, None),
            [title, repository, cart, pack] => (title, repository, cart, Some(pack)),
            _ => return None,
        };
        let sound = |text: &str, extra: &str| {
            text.len() <= 100
                && text.starts_with(|c: char| c.is_ascii_alphanumeric())
                && text
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
        };
        let valid = sound(title, " -'!&")
            && [Some(repository), Some(cart), pack]
                .into_iter()
                .flatten()
                .all(|name| sound(name, "-_."));
        valid.then(|| Self {
            title: title.to_owned(),
            repository: repository.to_owned(),
            cart: cart.to_owned(),
            pack: pack.map(str::to_owned),
        })
    }

    /// Where `file` of the game's latest release is.
    fn url(&self, file: &str) -> String {
        let owner = REPOSITORY.rsplit_once('/').map_or("", |(owner, _)| owner);
        format!(
            "{owner}/{}/releases/latest/download/{file}",
            self.repository
        )
    }
}

/// The games in a list. A line this build cannot read is logged and left
/// out, so a later format still gives the rest.
fn parse_list(text: &str) -> Vec<Game> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let game = Game::parse(line);
            if game.is_none() {
                eprintln!("Homebrew list: line not understood: {line:?}");
            }
            game
        })
        .take(MAX_GAMES)
        .collect()
}

/// Where the list is read from: the main branch, so it can grow without a
/// new release.
fn list_url() -> String {
    let raw = REPOSITORY.replace("https://github.com/", "https://raw.githubusercontent.com/");
    format!("{raw}/main/emulator/homebrew.txt")
}

/// Where downloads go.
pub(crate) struct Target {
    /// The library folder.
    pub folder: PathBuf,
    /// The settings file, which colour packs are kept beside.
    pub settings_path: Option<PathBuf>,
    /// CRC-32s of the cartridges already in the folder, under any name.
    pub have: Vec<u32>,
}

/// A cartridge file replaced by a new version.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Update {
    title: String,
    pub path: PathBuf,
    pub old_crc: u32,
    pub new_crc: u32,
}

/// What a download did.
#[derive(Debug, Default, Eq, PartialEq)]
pub(crate) struct Report {
    /// Titles of the games that were not there before.
    added: Vec<String>,
    pub updated: Vec<Update>,
    /// Games already there in their latest version.
    current: usize,
    /// Messages for what went wrong.
    pub failed: Vec<String>,
}

impl Report {
    /// What went right, in a sentence or two; `None` if nothing did.
    pub(crate) fn summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if !self.added.is_empty() {
            parts.push(format!("Added {}.", self.added.join(", ")));
        }
        if !self.updated.is_empty() {
            let titles: Vec<&str> = self.updated.iter().map(|u| u.title.as_str()).collect();
            parts.push(format!("Updated {}.", titles.join(", ")));
        }
        if parts.is_empty() && self.current > 0 && self.failed.is_empty() {
            parts.push("You already have the latest homebrew games.".to_owned());
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

enum Installed {
    Added,
    Updated(Update),
    Current,
}

/// Fetches a URL, up to a size limit.
type Fetch<'a> = &'a dyn Fn(&str, u64) -> Result<Vec<u8>, String>;

/// Downloads every game in the list to `target`, calling `progress` with a
/// line about each.
fn download_all(target: &Target, fetch: Fetch, progress: &dyn Fn(String)) -> Report {
    let list = fetch(&list_url(), MAX_LIST)
        .and_then(|bytes| String::from_utf8(bytes).map_err(|error| error.to_string()))
        .map(|text| parse_list(&text))
        .and_then(|games| {
            if games.is_empty() {
                return Err("it names no games".to_owned());
            }
            Ok(games)
        });
    let games = list.unwrap_or_else(|error| {
        eprintln!("Homebrew list: using the built-in one ({error})");
        parse_list(BUILT_IN_LIST)
    });
    let mut report = Report::default();
    for (index, game) in games.iter().enumerate() {
        progress(format!(
            "Downloading {} ({} of {})…",
            game.title,
            index + 1,
            games.len()
        ));
        let result = install_cart(game, target, fetch).and_then(|(installed, cart)| {
            match installed {
                Installed::Added => report.added.push(game.title.clone()),
                Installed::Updated(update) => report.updated.push(update),
                Installed::Current => report.current += 1,
            }
            install_pack(game, &cart, target, fetch)
                .map_err(|error| format!("its colour pack: {error}"))
        });
        if let Err(error) = result {
            report
                .failed
                .push(format!("Could not get {}: {error}", game.title));
        }
    }
    report
}

/// Downloads the game's cartridge and puts it in the folder, unless it is
/// there already.
fn install_cart(game: &Game, target: &Target, fetch: Fetch) -> Result<(Installed, Cart), String> {
    let bytes = fetch(&game.url(&game.cart), CART_SPACE as u64)?;
    let cart = Cart::from_bytes(&bytes).map_err(|error| error.to_string())?;
    if cart.header.is_none() {
        return Err("the download is not a Game.com cartridge".to_owned());
    }
    if target.have.contains(&cart.file_crc) {
        return Ok((Installed::Current, cart));
    }
    let path = target.folder.join(format!("{}.tgc", game.title));
    let installed = match path.try_exists() {
        Ok(false) => Installed::Added,
        Ok(true) => {
            let old = Cart::load(&path)
                .ok()
                .filter(|old| old.header.is_some() && old.title() == cart.title())
                .ok_or_else(|| {
                    format!(
                        "{} is a different file, so it was left alone",
                        path.display()
                    )
                })?;
            keep_copy(&path, &old)?;
            Installed::Updated(Update {
                title: game.title.clone(),
                path: path.clone(),
                old_crc: old.file_crc,
                new_crc: cart.file_crc,
            })
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    write_atomic(&path, &bytes)
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    Ok((installed, cart))
}

/// Where the copy of the cartridge at `path` goes when it is replaced. Not
/// a `.tgc`, so the library does not show it.
fn copy_path(path: &Path, crc: u32) -> PathBuf {
    path.with_extension(format!("{crc:08X}.tgc.bak"))
}

/// Copies `old`, the cartridge at `path`, before it is replaced: it may be
/// the player's own build, and save states only load with their version.
fn keep_copy(path: &Path, old: &Cart) -> Result<(), String> {
    let copy = copy_path(path, old.file_crc);
    write_atomic(&copy, old.file_bytes())
        .map_err(|error| format!("could not write {}: {error}", copy.display()))
}

/// Downloads the game's colour pack to where the app looks for it. One that
/// is there already stays: the player may have edited it.
fn install_pack(game: &Game, cart: &Cart, target: &Target, fetch: Fetch) -> Result<(), String> {
    let (Some(pack), Some(settings_path)) = (&game.pack, &target.settings_path) else {
        return Ok(());
    };
    let path = DesktopSettings::default_colour_pack(settings_path, cart.file_crc);
    if path.try_exists().map_err(|error| error.to_string())? {
        return Ok(());
    }
    let bytes = fetch(&game.url(pack), MAX_PACK_FILE)?;
    let text = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
    if !ColourPack::parse(text)?.matches_cart(cart) {
        return Err("it is for another version of the game".to_owned());
    }
    write_atomic(&path, &bytes)
        .map_err(|error| format!("could not write {}: {error}", path.display()))
}

enum Message {
    Progress(String),
    Done(Report),
}

/// The download and its button.
#[derive(Default)]
pub(crate) struct HomebrewDownload {
    /// Messages from the running download.
    running: Option<mpsc::Receiver<Message>>,
    progress: String,
}

impl HomebrewDownload {
    /// Starts the download, unless one is running.
    pub(crate) fn start(&mut self, target: Target) {
        if self.running.is_some() {
            return;
        }
        let (send, messages) = mpsc::channel();
        let failed = send.clone();
        let spawned = std::thread::Builder::new()
            .name("homebrew-download".to_owned())
            .spawn(move || {
                let agent = net::agent(TIMEOUT, 5);
                let tell = |message| {
                    let _ = send.send(message);
                };
                let report = download_all(
                    &target,
                    &|url, limit| net::download(&agent, url, limit),
                    &|line| tell(Message::Progress(line)),
                );
                tell(Message::Done(report));
            });
        if let Err(error) = spawned {
            let _ = failed.send(Message::Done(Report {
                failed: vec![format!("Could not start the download: {error}")],
                ..Report::default()
            }));
        }
        "Reading the list of games…".clone_into(&mut self.progress);
        self.running = Some(messages);
    }

    pub(super) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Takes in progress; returns the report once the download is done.
    pub(crate) fn poll(&mut self) -> Option<Report> {
        let messages = self.running.as_ref()?;
        let report = loop {
            match messages.try_recv() {
                Ok(Message::Progress(line)) => self.progress = line,
                Ok(Message::Done(report)) => break report,
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Report {
                        failed: vec!["The homebrew download stopped early.".to_owned()],
                        ..Report::default()
                    };
                }
            }
        };
        self.running = None;
        Some(report)
    }

    /// The button, or how far a running download is. Returns whether it was
    /// clicked.
    pub(super) fn button(&self, ui: &mut egui::Ui) -> bool {
        if self.is_running() {
            ui.spinner();
            ui.weak(&self.progress);
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            return false;
        }
        ui.small_button("Get homebrew games")
            .on_hover_text(
                "Download the free homebrew games by COMplete's author from GitHub \
                 into this folder, or update them, with their colour packs",
            )
            .clicked()
    }

    /// Finishes a download that replaced this file, as if it had run.
    #[cfg(test)]
    pub(crate) fn finish_with_update(&mut self, path: PathBuf, old_crc: u32, new_crc: u32) {
        let (send, messages) = mpsc::channel();
        let update = Update {
            title: "Game".to_owned(),
            path,
            old_crc,
            new_crc,
        };
        let report = Report {
            updated: vec![update],
            ..Report::default()
        };
        send.send(Message::Done(report)).unwrap();
        self.running = Some(messages);
    }

    /// Finishes a download that added and failed these, as if it had run.
    #[cfg(test)]
    pub(crate) fn finish_with(&mut self, added: &[&str], failed: &[&str]) {
        let own = |list: &[&str]| list.iter().map(|text| (*text).to_owned()).collect();
        let report = Report {
            added: own(added),
            failed: own(failed),
            ..Report::default()
        };
        let (send, messages) = mpsc::channel();
        send.send(Message::Done(report)).unwrap();
        self.running = Some(messages);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::test_directory;
    use std::collections::HashMap;
    use std::fs;

    const LIST: &str = "Tide Pool | tide | Tide.tgc | Tide.gcpack\n";

    fn cart(title: &[u8; 9], fill: u8) -> Vec<u8> {
        let mut rom = vec![fill; 0x8000];
        rom[5..14].copy_from_slice(gc_core::cart::HEADER_MAGIC);
        rom[0x11..0x1A].copy_from_slice(title);
        rom
    }

    fn pack_for(rom: &[u8]) -> Vec<u8> {
        ColourPack::for_cart(&Cart::from_bytes(rom).unwrap())
            .to_text()
            .into_bytes()
    }

    fn target(directory: &Path) -> Target {
        let folder = directory.join("games");
        fs::create_dir_all(&folder).unwrap();
        Target {
            folder,
            settings_path: Some(directory.join("desktop.txt")),
            have: Vec::new(),
        }
    }

    /// Runs a download where the list is `list` and the first game's release
    /// holds `files`.
    fn run(target: &Target, list: &str, files: &[(&str, Vec<u8>)]) -> Report {
        let game = parse_list(list).remove(0);
        let mut served: HashMap<String, Vec<u8>> = files
            .iter()
            .map(|(name, bytes)| (game.url(name), bytes.clone()))
            .collect();
        served.insert(list_url(), list.as_bytes().to_vec());
        download_all(
            target,
            &|url, _| served.get(url).cloned().ok_or_else(|| "404".to_owned()),
            &|_| {},
        )
    }

    #[test]
    fn the_built_in_list_is_understood() {
        let lines = BUILT_IN_LIST
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .count();
        let games = parse_list(BUILT_IN_LIST);
        assert!(!games.is_empty());
        assert_eq!(games.len(), lines);
    }

    #[test]
    fn a_line_cannot_name_a_place_outside_the_folder_or_the_owner() {
        for line in [
            "",
            "Title | repo",
            "Title | repo | a.tgc | a.gcpack | more",
            "../Title | repo | a.tgc",
            "C:Title | repo | a.tgc",
            "Title | ../other/repo | a.tgc",
            "Title | .. | a.tgc",
            "Title | repo | ../../a.tgc",
            "Title | repo | a.tgc?x=1",
            "Title | repo | a.tgc | ",
            " | repo | a.tgc",
        ] {
            assert_eq!(Game::parse(line), None, "{line:?}");
        }
        assert_eq!(Game::parse(&format!("{} | r | c", "a".repeat(101))), None);
        let game = Game::parse("Tide Pool | tide | Tide.tgc").unwrap();
        assert_eq!(
            game.url(&game.cart),
            "https://github.com/jonknibbs/tide/releases/latest/download/Tide.tgc"
        );
    }

    #[test]
    fn adds_a_game_with_its_pack_then_leaves_it_then_updates_it() {
        let directory = test_directory("homebrew-add");
        let mut target = target(&directory);
        let first = cart(b"TIDE POOL", 1);
        let files = [
            ("Tide.tgc", first.clone()),
            ("Tide.gcpack", pack_for(&first)),
        ];
        let report = run(&target, LIST, &files);
        assert_eq!(report.summary().unwrap(), "Added Tide Pool.");
        assert_eq!(report.failed, Vec::<String>::new());
        let path = target.folder.join("Tide Pool.tgc");
        assert_eq!(fs::read(&path).unwrap(), first);
        let crc = Cart::from_bytes(&first).unwrap().file_crc;
        let settings_path = target.settings_path.clone().unwrap();
        let pack = DesktopSettings::default_colour_pack(&settings_path, crc);
        assert!(pack.is_file());

        // Had already: nothing is written, nor an edited pack replaced.
        fs::write(&pack, "edited").unwrap();
        fs::remove_file(&path).unwrap();
        target.have = vec![crc];
        let report = run(&target, LIST, &files);
        assert_eq!(
            report.summary().unwrap(),
            "You already have the latest homebrew games."
        );
        assert!(!path.exists(), "it is in the folder under another name");
        assert_eq!(fs::read_to_string(&pack).unwrap(), "edited");

        fs::write(&path, &first).unwrap();
        let second = cart(b"TIDE POOL", 2);
        let files = [
            ("Tide.tgc", second.clone()),
            ("Tide.gcpack", pack_for(&second)),
        ];
        let report = run(&target, LIST, &files);
        assert_eq!(report.summary().unwrap(), "Updated Tide Pool.");
        assert_eq!(fs::read(&path).unwrap(), second);
        assert_eq!(report.updated[0].old_crc, crc);
        assert_eq!(fs::read(copy_path(&path, crc)).unwrap(), first, "kept");
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn keeps_another_file_of_the_same_name() {
        let directory = test_directory("homebrew-other-file");
        let target = target(&directory);
        let path = target.folder.join("Tide Pool.tgc");
        for other in [cart(b"OTHERGAME", 1), b"notes".to_vec()] {
            fs::write(&path, &other).unwrap();
            let report = run(&target, LIST, &[("Tide.tgc", cart(b"TIDE POOL", 1))]);
            assert_eq!(report.summary(), None);
            assert!(report.failed[0].contains("left alone"), "{report:?}");
            assert_eq!(fs::read(&path).unwrap(), other);
        }
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn writes_no_bad_download() {
        let directory = test_directory("homebrew-bad");
        let target = target(&directory);
        let good = cart(b"TIDE POOL", 1);
        for bad in [
            Vec::new(),
            good[..good.len() - 1].to_vec(),
            vec![0; good.len()],
            b"<html>".to_vec(),
        ] {
            let report = run(&target, LIST, &[("Tide.tgc", bad)]);
            assert_eq!(report.failed.len(), 1);
            assert_eq!(report.summary(), None);
        }
        assert_eq!(fs::read_dir(&target.folder).unwrap().count(), 0);

        // A bad pack: the game is still added.
        let settings_path = target.settings_path.clone().unwrap();
        let packs = DesktopSettings::colour_pack_dir(&settings_path);
        for bad in [
            pack_for(&cart(b"TIDE POOL", 9)),
            b"gc-colour-pack 1\ncart".to_vec(),
            vec![0xFF; 8],
        ] {
            let files = [("Tide.tgc", good.clone()), ("Tide.gcpack", bad)];
            let report = run(&target, LIST, &files);
            assert!(report.failed[0].contains("its colour pack"), "{report:?}");
            assert!(target.folder.join("Tide Pool.tgc").is_file());
            assert!(!packs.exists());
        }
        let _ = fs::remove_dir_all(directory);
    }

    #[test]
    fn falls_back_to_the_built_in_list() {
        let directory = test_directory("homebrew-fallback");
        let target = target(&directory);
        for list in [
            None,
            Some(Vec::new()),
            Some(vec![0xFF]),
            Some(b"<html>".to_vec()),
        ] {
            let report = download_all(
                &target,
                &|url, _| {
                    list.clone()
                        .filter(|_| url == list_url())
                        .ok_or_else(|| "offline".to_owned())
                },
                &|_| {},
            );
            assert_eq!(report.failed.len(), parse_list(BUILT_IN_LIST).len());
        }
        let _ = fs::remove_dir_all(directory);
    }

    /// Uses the network: run it by hand with
    /// `cargo test -p gc-desktop -- --ignored downloads_the_real_games`.
    #[test]
    #[ignore = "uses the network"]
    fn downloads_the_real_games() {
        let directory = test_directory("homebrew-real");
        let target = target(&directory);
        let agent = net::agent(TIMEOUT, 5);
        let report = download_all(
            &target,
            &|url, limit| net::download(&agent, url, limit),
            &|line| println!("{line}"),
        );
        println!("{report:?}");
        assert_eq!(report.failed, Vec::<String>::new());
        assert!(report.added.len() >= 4);
        let readme = list_url().replace("emulator/homebrew.txt", "README.md");
        assert!(net::download(&agent, &readme, 1 << 20).is_ok());
        assert!(
            net::download(&agent, &readme, 10).is_err(),
            "the size limit holds"
        );
        let _ = fs::remove_dir_all(directory);
    }
}
