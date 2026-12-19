//! Help > What's new: the repository's CHANGELOG.md, built into the app. It
//! also opens once by itself on the first start after an update.

use eframe::egui;

use crate::about::{APP_NAME, VERSION};
use crate::theme::space;
use crate::version::Version;

pub(crate) const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

/// One `## ` section of the changelog: a release, or the changes not yet
/// released.
#[derive(Debug)]
struct Section {
    /// The version and date ("0.2.3 - 2026-12-18"), or "Unreleased".
    title: &'static str,
    /// `None` for Unreleased.
    version: Option<Version>,
    blocks: Vec<Block>,
}

#[derive(Debug, PartialEq)]
enum Block {
    /// A `### ` heading: Added, Changed or Fixed.
    Heading(&'static str),
    /// A `- ` list item, its wrapped lines joined.
    Item(String),
    /// A paragraph, its lines joined.
    Text(String),
}

/// The heading of the newest section the window shows (one with entries):
/// Unreleased in a development build, else this version's.
#[cfg(test)]
pub(crate) fn newest_shown_title() -> Option<&'static str> {
    sections(CHANGELOG)
        .into_iter()
        .find(|section| !section.blocks.is_empty())
        .map(|section| section.title)
}

/// Reads the changelog's sections, newest first. The text before the first
/// `## ` heading (how to write the changelog) is not shown.
fn sections(changelog: &'static str) -> Vec<Section> {
    let mut sections: Vec<Section> = Vec::new();
    // Whether the line before was part of the last block, so a line that
    // follows it continues that block.
    let mut continues = false;
    for line in changelog.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            let version = title.split(" - ").next().and_then(Version::parse);
            sections.push(Section {
                title,
                version,
                blocks: Vec::new(),
            });
            continues = false;
            continue;
        }
        let Some(section) = sections.last_mut() else {
            continue;
        };
        let text = line.trim();
        if text.is_empty() {
            continues = false;
            continue;
        }
        if let Some(heading) = line.strip_prefix("### ") {
            section.blocks.push(Block::Heading(heading.trim()));
            continues = false;
        } else if let Some(item) = line.strip_prefix("- ") {
            section.blocks.push(Block::Item(item.trim().to_owned()));
            continues = true;
        } else if let (true, Some(Block::Item(item) | Block::Text(item))) =
            (continues, section.blocks.last_mut())
        {
            item.push(' ');
            item.push_str(text);
        } else {
            section.blocks.push(Block::Text(text.to_owned()));
            continues = true;
        }
    }
    sections
}

#[derive(Default)]
pub(crate) struct WhatsNew {
    pub open: bool,
    /// The version the user ran before, while the window is open after an
    /// update; `None` when they ran one from before this window existed.
    updated_from: Option<Version>,
    /// Whether it opened by itself after an update.
    after_update: bool,
    /// Read when the window first opens.
    sections: Vec<Section>,
}

impl WhatsNew {
    /// At startup: when this build is newer than the last one the user ran
    /// (`last_seen`), opens the window and records this build as seen. A new
    /// user, whom the welcome guide greets, only has it recorded. Returns
    /// whether `last_seen` changed, so the settings need saving.
    pub(crate) fn note_startup(&mut self, last_seen: &mut Option<Version>, new_user: bool) -> bool {
        let current = Version::current();
        if last_seen.is_some_and(|seen| seen >= current) {
            return false;
        }
        if !new_user {
            self.open = true;
            self.after_update = true;
            self.updated_from = *last_seen;
        }
        *last_seen = Some(current);
        true
    }

    /// Whether a section starts expanded: the changes not yet released and,
    /// after an update, every version since the one the user had; otherwise
    /// this version's.
    fn starts_open(&self, version: Option<Version>) -> bool {
        match (version, self.updated_from) {
            (None, _) => true,
            (Some(version), Some(from)) => version > from,
            (Some(version), None) => version >= Version::current(),
        }
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        if self.sections.is_empty() {
            self.sections = sections(CHANGELOG);
        }
        let mut open = self.open;
        egui::Window::new("What's new")
            .open(&mut open)
            .collapsible(false)
            .default_width(460.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                if self.after_update {
                    ui.label(match self.updated_from {
                        Some(from) => {
                            format!("{APP_NAME} has been updated from {from} to {VERSION}.")
                        }
                        None => format!("{APP_NAME} has been updated to {VERSION}."),
                    });
                    ui.add_space(space::S);
                }
                let max_height = ui.ctx().screen_rect().height() * 0.6;
                egui::ScrollArea::vertical()
                    .max_height(max_height)
                    .show(ui, |ui| {
                        for section in self.sections.iter().filter(|s| !s.blocks.is_empty()) {
                            egui::CollapsingHeader::new(section.title)
                                .id_salt(section.title)
                                .default_open(self.starts_open(section.version))
                                .show(ui, |ui| show_blocks(ui, &section.blocks));
                        }
                    });
            });
        if !open {
            self.after_update = false;
            self.updated_from = None;
        }
        self.open = open;
    }
}

fn show_blocks(ui: &mut egui::Ui, blocks: &[Block]) {
    for block in blocks {
        match block {
            Block::Heading(heading) => {
                ui.add_space(space::XS);
                ui.strong(*heading);
            }
            Block::Item(item) => {
                ui.horizontal_top(|ui| {
                    ui.label("•");
                    ui.vertical(|ui| ui.label(item));
                });
            }
            Block::Text(text) => {
                ui.label(text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changelog_describes_this_version() {
        let sections = sections(CHANGELOG);
        let current = Version::current();
        let section = sections
            .iter()
            .find(|section| section.version == Some(current))
            .unwrap_or_else(|| {
                panic!("CHANGELOG.md needs a \"## {current} - <date>\" section for this version")
            });
        assert!(
            section
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Item(_))),
            "{current} lists no changes"
        );
    }

    #[test]
    fn the_changelog_headings_are_versions_newest_first() {
        let sections = sections(CHANGELOG);
        let mut newer: Option<Version> = None;
        for (index, section) in sections.iter().enumerate() {
            if section.title == "Unreleased" {
                assert_eq!(index, 0, "Unreleased comes first");
                continue;
            }
            let version = section.version.unwrap_or_else(|| {
                panic!("heading {:?} is not \"<version> - <date>\"", section.title)
            });
            let date = section.title.split(" - ").nth(1).unwrap_or("");
            let date_shape = date.len() == 10
                && date.bytes().enumerate().all(|(at, byte)| match at {
                    4 | 7 => byte == b'-',
                    _ => byte.is_ascii_digit(),
                });
            assert!(date_shape, "{:?} needs a YYYY-MM-DD date", section.title);
            if let Some(newer) = newer {
                assert!(version < newer, "{version} is listed above {newer}");
            }
            newer = Some(version);
        }
        assert!(newer.is_some(), "no released versions");
    }

    #[test]
    fn reads_headings_items_and_paragraphs() {
        let text = "# Changelog\n\nIntro, not shown.\n\n## Unreleased\n\n\
                    ## 1.2.0 - 2027-01-02\n\nFirst line\nsecond line.\n\n### Added\n\n\
                    - One\n  wrapped.\n- Two\n\n### Fixed\n\n- Three\n";
        let sections = sections(text);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].title, "Unreleased");
        assert_eq!(sections[0].version, None);
        assert!(sections[0].blocks.is_empty());
        assert_eq!(sections[1].version, Version::parse("1.2.0"));
        assert_eq!(
            sections[1].blocks,
            [
                Block::Text("First line second line.".to_owned()),
                Block::Heading("Added"),
                Block::Item("One wrapped.".to_owned()),
                Block::Item("Two".to_owned()),
                Block::Heading("Fixed"),
                Block::Item("Three".to_owned()),
            ]
        );
        // Windows line endings read the same.
        let crlf: &'static str = Box::leak(text.replace('\n', "\r\n").into_boxed_str());
        assert_eq!(super::sections(crlf)[1].blocks, sections[1].blocks);
    }

    #[test]
    fn opens_once_after_an_update_but_not_for_a_new_user() {
        let current = Version::current();
        let older = Version {
            major: 0,
            minor: 0,
            patch: 0,
        };
        let newer = Version {
            major: current.major + 1,
            ..current
        };

        // A new user: recorded, not shown.
        let mut window = WhatsNew::default();
        let mut seen = None;
        assert!(window.note_startup(&mut seen, true));
        assert!(!window.open);
        assert_eq!(seen, Some(current));

        // Updated from an older version: shown, newer versions expanded.
        let mut window = WhatsNew::default();
        let mut seen = Some(older);
        assert!(window.note_startup(&mut seen, false));
        assert!(window.open && window.after_update);
        assert_eq!((window.updated_from, seen), (Some(older), Some(current)));
        assert!(window.starts_open(Some(current)));
        assert!(!window.starts_open(Some(older)));

        // Updated from a build before this window: shown, this version expanded.
        let mut window = WhatsNew::default();
        let mut seen = None;
        assert!(window.note_startup(&mut seen, false));
        assert!(window.open);
        assert_eq!((window.updated_from, seen), (None, Some(current)));
        assert!(window.starts_open(Some(current)) && window.starts_open(None));
        assert!(!window.starts_open(Some(older)));

        // The same version again, or an older build after a newer one: nothing.
        for last in [current, newer] {
            let mut window = WhatsNew::default();
            let mut seen = Some(last);
            assert!(!window.note_startup(&mut seen, false));
            assert!(!window.open);
            assert_eq!(seen, Some(last));
        }
    }
}
