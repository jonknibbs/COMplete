//! The game library: the cartridges in a ROM folder, with
//! what the app knows about each (compatibility list entry, colour pack,
//! favourite, last played, play time), searched, filtered and sorted for the
//! home screen in `view`.

pub(crate) mod homebrew;
pub(crate) mod thumbs;
mod view;

pub(crate) use view::LibraryAction;

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gc_core::Cart;

/// The play log's file name, beside the settings.
pub(crate) const FILE_NAME: &str = "library.txt";

/// Emulated frames per second, for turning frames played into time.
const FRAMES_PER_SECOND: f64 = crate::ui::TARGET_FPS;

/// One cartridge file in the library folder.
#[derive(Clone, Debug)]
pub(crate) struct LibraryEntry {
    pub path: PathBuf,
    /// The file name without its extension.
    pub name: String,
    /// The title in the cartridge header.
    pub header_title: String,
    /// CRC-32 of the file, as the settings and colour packs key it.
    pub crc: u32,
    /// The compatibility list entry, if the cartridge is in it.
    pub compat: Option<&'static gc_enhance::compat::Entry>,
    pub has_colour_pack: bool,
}

impl LibraryEntry {
    /// The name shown: the compatibility list's title, else the file name.
    pub(crate) fn title(&self) -> &str {
        self.compat.map_or(self.name.as_str(), |entry| entry.title)
    }
}

/// What the app remembers about playing one cartridge.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlayStats {
    /// When it was last put in slot 1, in seconds since the Unix epoch.
    pub last_played: Option<u64>,
    /// Emulated frames run with it in slot 1.
    pub frames: u64,
    pub favourite: bool,
}

impl PlayStats {
    pub(crate) fn play_seconds(&self) -> u64 {
        (self.frames as f64 / FRAMES_PER_SECOND) as u64
    }
}

/// Play statistics by cartridge CRC-32, kept in `library.txt`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlayLog {
    pub carts: BTreeMap<u32, PlayStats>,
}

impl PlayLog {
    /// A missing file is an empty log.
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        match crate::app_state::read_config_text(path) {
            Ok(contents) => Self::parse(&contents),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Could not read {}: {error}", path.display())),
        }
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        crate::settings::write_atomic(path, self.serialize().as_bytes())
    }

    /// Lines of `cart=CRC last_played frames favourite`, with `-` for a
    /// cartridge never put in.
    fn parse(contents: &str) -> Result<Self, String> {
        let mut log = Self::default();
        for (index, line) in contents.lines().enumerate() {
            let line_no = index + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line == "version=1" {
                continue;
            }
            let bad = || format!("line {line_no} of the play log is not understood");
            let value = line.strip_prefix("cart=").ok_or_else(bad)?;
            let fields: Vec<&str> = value.split_whitespace().collect();
            let [crc, last, frames, favourite] = fields[..] else {
                return Err(bad());
            };
            let crc = u32::from_str_radix(crc, 16).map_err(|_| bad())?;
            let last_played = match last {
                "-" => None,
                value => Some(value.parse().map_err(|_| bad())?),
            };
            let stats = PlayStats {
                last_played,
                frames: frames.parse().map_err(|_| bad())?,
                favourite: match favourite {
                    "favourite" => true,
                    "-" => false,
                    _ => return Err(bad()),
                },
            };
            log.carts.insert(crc, stats);
        }
        Ok(log)
    }

    fn serialize(&self) -> String {
        let mut out = String::from(
            "# Game.com library: CRC, last played (Unix time), frames played, favourite\nversion=1\n",
        );
        for (crc, stats) in &self.carts {
            if *stats == PlayStats::default() {
                continue;
            }
            let last = stats
                .last_played
                .map_or_else(|| "-".to_owned(), |time| time.to_string());
            let favourite = if stats.favourite { "favourite" } else { "-" };
            out.push_str(&format!(
                "cart={crc:08X} {last} {} {favourite}\n",
                stats.frames
            ));
        }
        out
    }

    pub(crate) fn stats(&self, crc: u32) -> PlayStats {
        self.carts.get(&crc).cloned().unwrap_or_default()
    }

    pub(crate) fn stats_mut(&mut self, crc: u32) -> &mut PlayStats {
        self.carts.entry(crc).or_default()
    }
}

/// What is known of a file from an earlier scan: its size and change time
/// then, and the entry read from it (`None`: not a cartridge).
pub(crate) type ScanCache = HashMap<PathBuf, (u64, Option<SystemTime>, Option<LibraryEntry>)>;

/// Reads every `.tgc` file in `folder` (not its subfolders), sorted by name.
/// Files that are not cartridges are left out and counted. Files unchanged
/// since they went into `cache` are not read again.
pub(crate) fn scan(
    folder: &Path,
    has_colour_pack: impl Fn(u32) -> bool,
    cache: &mut ScanCache,
) -> Result<(Vec<LibraryEntry>, usize), String> {
    let read = std::fs::read_dir(folder)
        .map_err(|error| format!("Could not open {}: {error}", folder.display()))?;
    let mut entries = Vec::new();
    let mut unreadable = 0;
    for file in read.flatten() {
        let path = file.path();
        let is_cart = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("tgc"));
        // Follows symbolic links, as `DirEntry::metadata` does not.
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !is_cart || !metadata.is_file() {
            continue;
        }
        let stamp = (metadata.len(), metadata.modified().ok());
        if let Some((len, modified, entry)) = cache.get(&path)
            && (*len, *modified) == stamp
        {
            match entry {
                Some(entry) => entries.push(LibraryEntry {
                    has_colour_pack: has_colour_pack(entry.crc),
                    ..entry.clone()
                }),
                None => unreadable += 1,
            }
            continue;
        }
        let Ok(cart) = Cart::load(&path) else {
            cache.insert(path, (stamp.0, stamp.1, None));
            unreadable += 1;
            continue;
        };
        let name = path
            .file_stem()
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        let entry = LibraryEntry {
            header_title: cart.title().trim().to_owned(),
            crc: cart.file_crc,
            compat: gc_enhance::compat::lookup(cart.file_crc, cart.file_size),
            has_colour_pack: has_colour_pack(cart.file_crc),
            name,
            path: path.clone(),
        };
        cache.insert(path, (stamp.0, stamp.1, Some(entry.clone())));
        entries.push(entry);
    }
    entries.sort_by_key(|entry| entry.name.to_lowercase());
    Ok((entries, unreadable))
}

/// Save the play log at least this often while playing (about a minute).
const SAVE_EVERY_FRAMES: u64 = 3600;

/// The library's state: the home screen, what was found in the folder,
/// and the play log.
pub(crate) struct Library {
    /// The home screen shows in place of the game screen.
    pub(crate) open: bool,
    /// Opened at startup in place of the cartridge prompt: closing it starts
    /// the BIOS without a cartridge.
    pub(crate) startup: bool,
    /// Emulation was running when the home screen opened.
    pub(crate) resume_on_close: bool,
    /// The folder last scanned, and what was in it.
    pub(crate) folder: Option<PathBuf>,
    pub(crate) entries: Vec<LibraryEntry>,
    /// Why the folder could not be read, or what was left out.
    pub(crate) message: Option<String>,
    pub(crate) filter: Filter,
    pub(crate) sort: Sort,
    /// Grid of tiles, or a list.
    pub(crate) grid: bool,
    /// File of the cartridge last clicked (copies share a CRC).
    pub(crate) selected: Option<PathBuf>,
    pub(crate) log: crate::app_state::ConfigFile<PlayLog>,
    /// Frames played since the log was last saved.
    pub(crate) unsaved_frames: u64,
    /// The CRC-32 of the file in slot 1 as the library knows it (before
    /// any patch), which play time is counted against.
    pub(crate) playing: Option<u32>,
    pub(crate) scan_cache: ScanCache,
    /// Thumbnails and box art.
    pub(crate) pictures: thumbs::Pictures,
    /// Where the pictures are kept (`library/` beside the settings).
    pub(crate) picture_dir: Option<PathBuf>,
    /// Take thumbnails of cartridges that have none (off in unit tests,
    /// which would otherwise boot every test cartridge in the background).
    pub(crate) auto_thumbnails: bool,
    /// The "Get homebrew games" download.
    pub(crate) homebrew: homebrew::HomebrewDownload,
}

impl Library {
    pub(crate) fn new(log_path: Result<PathBuf, String>) -> Self {
        let picture_dir = log_path
            .as_ref()
            .ok()
            .and_then(|path| path.parent())
            .map(|dir| dir.join(thumbs::DIR_NAME));
        Self {
            open: false,
            startup: false,
            resume_on_close: false,
            folder: None,
            entries: Vec::new(),
            message: None,
            filter: Filter::default(),
            sort: Sort::default(),
            grid: true,
            selected: None,
            log: crate::app_state::ConfigFile::load(log_path, PlayLog::load, PlayLog::default),
            unsaved_frames: 0,
            playing: None,
            scan_cache: ScanCache::new(),
            pictures: thumbs::Pictures::default(),
            picture_dir,
            auto_thumbnails: !cfg!(test),
            homebrew: homebrew::HomebrewDownload::default(),
        }
    }

    /// Adds `frames` emulated frames to slot 1's cartridge's play time,
    /// saving the log about once a minute. The counts saturate: a damaged
    /// log can hold any number.
    pub(crate) fn record_play(&mut self, frames: u64) {
        let Some(crc) = self.playing else {
            return;
        };
        if frames == 0 {
            return;
        }
        let stats = self.log.stats_mut(crc);
        stats.frames = stats.frames.saturating_add(frames);
        self.unsaved_frames = self.unsaved_frames.saturating_add(frames);
        if self.unsaved_frames >= SAVE_EVERY_FRAMES {
            self.save_log();
        }
    }

    /// Gives a new version of a cartridge the old one's favourite and play
    /// time, unless it has its own.
    fn carry_over(&mut self, old_crc: u32, new_crc: u32) {
        if self.log.stats(new_crc) == PlayStats::default() {
            let stats = self.log.stats(old_crc);
            *self.log.stats_mut(new_crc) = stats;
        }
    }

    /// Writes the play log; a failure shows on the home screen.
    pub(crate) fn save_log(&mut self) {
        self.unsaved_frames = 0;
        if self.log.path.is_err() {
            return;
        }
        self.log.store(PlayLog::save, |path, error| {
            format!("Could not save play times to {}: {error}", path.display())
        });
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Sort {
    #[default]
    Title,
    LastPlayed,
    PlayTime,
}

impl Sort {
    pub(crate) const ALL: [Self; 3] = [Self::Title, Self::LastPlayed, Self::PlayTime];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::LastPlayed => "Last played",
            Self::PlayTime => "Play time",
        }
    }
}

/// Which cartridges the home screen shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Filter {
    /// Matched against the title, file name and header title, any case.
    pub search: String,
    pub favourites: bool,
    /// Only those in the compatibility list.
    pub listed: bool,
    pub colour_pack: bool,
}

impl Filter {
    pub(crate) fn matches(&self, entry: &LibraryEntry, stats: &PlayStats) -> bool {
        let search = self.search.trim().to_lowercase();
        (search.is_empty()
            || [
                entry.title(),
                entry.name.as_str(),
                entry.header_title.as_str(),
            ]
            .iter()
            .any(|text| text.to_lowercase().contains(&search)))
            && (!self.favourites || stats.favourite)
            && (!self.listed || entry.compat.is_some())
            && (!self.colour_pack || entry.has_colour_pack)
    }
}

/// Indices into `entries` of those `filter` lets through, in `sort` order
/// (most recent and longest played first; then by title).
pub(crate) fn arrange(
    entries: &[LibraryEntry],
    log: &PlayLog,
    filter: &Filter,
    sort: Sort,
) -> Vec<usize> {
    let mut shown: Vec<usize> = (0..entries.len())
        .filter(|&index| filter.matches(&entries[index], &log.stats(entries[index].crc)))
        .collect();
    shown.sort_by(|&a, &b| {
        let (a_stats, b_stats) = (log.stats(entries[a].crc), log.stats(entries[b].crc));
        let by_title = || {
            entries[a]
                .title()
                .to_lowercase()
                .cmp(&entries[b].title().to_lowercase())
        };
        match sort {
            Sort::Title => by_title(),
            Sort::LastPlayed => b_stats
                .last_played
                .cmp(&a_stats.last_played)
                .then_with(by_title),
            Sort::PlayTime => b_stats.frames.cmp(&a_stats.frames).then_with(by_title),
        }
    });
    shown
}

/// "2 h 05 min", "12 min", "under a minute" or "never".
pub(crate) fn play_time_label(stats: &PlayStats) -> String {
    let seconds = stats.play_seconds();
    match (seconds / 3600, seconds / 60 % 60) {
        _ if stats.frames == 0 => "Not played".to_owned(),
        (0, 0) => "Under a minute".to_owned(),
        (0, minutes) => format!("{minutes} min"),
        (hours, minutes) => format!("{hours} h {minutes:02} min"),
    }
}

/// "Today", "Yesterday", "3 days ago" or a date, against `now` (both Unix
/// seconds); "Never" when not played.
pub(crate) fn last_played_label(last_played: Option<u64>, now: u64) -> String {
    use chrono::{DateTime, Local};
    let Some(last) = last_played else {
        return "Never".to_owned();
    };
    let local = |time: u64| {
        DateTime::from_timestamp(time as i64, 0).map(|time| time.with_timezone(&Local).date_naive())
    };
    match (local(last), local(now)) {
        (Some(day), Some(today)) => match (today - day).num_days() {
            days if days <= 0 => "Today".to_owned(),
            1 => "Yesterday".to_owned(),
            days @ 2..=6 => format!("{days} days ago"),
            _ => day.format("%d %b %Y").to_string(),
        },
        _ => "Never".to_owned(),
    }
}

/// Seconds since the Unix epoch.
pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, crc: u32, listed: bool, pack: bool) -> LibraryEntry {
        LibraryEntry {
            path: PathBuf::from(format!("{name}.tgc")),
            name: name.to_owned(),
            header_title: name.to_uppercase(),
            crc,
            compat: listed.then(|| gc_enhance::compat::ENTRIES.first().unwrap()),
            has_colour_pack: pack,
        }
    }

    #[test]
    fn play_log_round_trips_and_rejects_nonsense() {
        let mut log = PlayLog::default();
        *log.stats_mut(0x1234_ABCD) = PlayStats {
            last_played: Some(1_765_000_000),
            frames: 3600,
            favourite: true,
        };
        log.stats_mut(0x0000_0001).frames = 10;
        log.stats_mut(0x0000_0002); // never played: not written
        let text = log.serialize();
        assert!(!text.contains("00000002"));
        let read = PlayLog::parse(&text).unwrap();
        assert_eq!(read.stats(0x1234_ABCD), log.stats(0x1234_ABCD));
        assert_eq!(read.stats(1).frames, 10);
        assert_eq!(read.stats(1).last_played, None);
        for bad in [
            "cart=xyz - 0 -",
            "cart=00000001 - 0",
            "cart=00000001 - 0 maybe",
            "other=1",
        ] {
            assert!(PlayLog::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn play_time_saturates_on_a_damaged_log() {
        let mut library = Library::new(Err("no folder".into()));
        *library.log = PlayLog::parse("cart=00000001 - 18446744073709551615 -").unwrap();
        library.playing = Some(1);
        library.record_play(60);
        assert_eq!(library.log.stats(1).frames, u64::MAX);
    }

    #[test]
    fn filters_and_sorts() {
        let entries = vec![
            entry("Sonic Jam", 1, true, false),
            entry("Batman", 2, false, true),
            entry("Lights Out", 3, false, false),
        ];
        let mut log = PlayLog::default();
        *log.stats_mut(2) = PlayStats {
            last_played: Some(200),
            frames: 100,
            favourite: true,
        };
        *log.stats_mut(3) = PlayStats {
            last_played: Some(300),
            frames: 50,
            favourite: false,
        };
        let titles = |shown: Vec<usize>| -> Vec<String> {
            shown
                .into_iter()
                .map(|index| entries[index].name.clone())
                .collect()
        };
        let all = Filter::default();
        // Listed entries take the list's title, so sort on that.
        let listed_title = entries[0].title().to_lowercase();
        let mut expected = [
            ("batman".to_owned(), "Batman"),
            ("lights out".to_owned(), "Lights Out"),
            (listed_title, "Sonic Jam"),
        ];
        expected.sort();
        assert_eq!(
            titles(arrange(&entries, &log, &all, Sort::Title)),
            expected
                .iter()
                .map(|(_, name)| name.to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            titles(arrange(&entries, &log, &all, Sort::LastPlayed))[..2],
            ["Lights Out", "Batman"]
        );
        assert_eq!(
            titles(arrange(&entries, &log, &all, Sort::PlayTime))[..2],
            ["Batman", "Lights Out"]
        );
        let only = |filter: Filter| titles(arrange(&entries, &log, &filter, Sort::Title));
        assert_eq!(
            only(Filter {
                favourites: true,
                ..all.clone()
            }),
            ["Batman"]
        );
        assert_eq!(
            only(Filter {
                listed: true,
                ..all.clone()
            }),
            ["Sonic Jam"]
        );
        assert_eq!(
            only(Filter {
                colour_pack: true,
                ..all.clone()
            }),
            ["Batman"]
        );
        assert_eq!(
            only(Filter {
                search: "LIGHTS".into(),
                ..all.clone()
            }),
            ["Lights Out"]
        );
        assert_eq!(
            only(Filter {
                search: "sonic jam".into(),
                ..all.clone()
            }),
            ["Sonic Jam"],
            "the file name matches even when the list's title differs"
        );
    }

    #[test]
    fn labels() {
        let played = |frames| PlayStats {
            frames,
            ..PlayStats::default()
        };
        assert_eq!(play_time_label(&played(0)), "Not played");
        assert_eq!(play_time_label(&played(600)), "Under a minute");
        let minutes = |m: f64| (m * 60.0 * FRAMES_PER_SECOND).ceil() as u64;
        assert_eq!(play_time_label(&played(minutes(12.0))), "12 min");
        assert_eq!(play_time_label(&played(minutes(125.0))), "2 h 05 min");

        let now = 1_765_000_000;
        assert_eq!(last_played_label(None, now), "Never");
        assert_eq!(last_played_label(Some(now), now), "Today");
        assert_eq!(last_played_label(Some(now - 3 * 86_400), now), "3 days ago");
        assert!(last_played_label(Some(now - 40 * 86_400), now).contains(' '));
    }
}
