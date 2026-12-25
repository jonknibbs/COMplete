use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, Key};
use gc_core::bus::button;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub(crate) enum Control {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    C,
    D,
    Menu,
    Pause,
    Sound,
    Power,
}

impl Control {
    pub(crate) const ALL: [Self; 12] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::Menu,
        Self::Pause,
        Self::Sound,
        Self::Power,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Up => "Up",
            Self::Down => "Down",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::Menu => "Menu",
            Self::Pause => "Pause",
            Self::Sound => "Sound",
            Self::Power => "Power",
        }
    }

    fn default_key(self) -> Key {
        match self {
            Self::Up => Key::ArrowUp,
            Self::Down => Key::ArrowDown,
            Self::Left => Key::ArrowLeft,
            Self::Right => Key::ArrowRight,
            Self::A => Key::Z,
            Self::B => Key::X,
            Self::C => Key::A,
            Self::D => Key::S,
            Self::Menu => Key::Enter,
            Self::Pause => Key::Space,
            Self::Sound => Key::M,
            Self::Power => Key::P,
        }
    }

    pub(crate) fn mask(self) -> u16 {
        match self {
            Self::Up => button::UP,
            Self::Down => button::DOWN,
            Self::Left => button::LEFT,
            Self::Right => button::RIGHT,
            Self::A => button::A,
            Self::B => button::B,
            Self::C => button::C,
            Self::D => button::D,
            Self::Menu => button::MENU,
            Self::Pause => button::PAUSE,
            Self::Sound => button::SOUND,
            Self::Power => button::POWER,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct KeyBindings {
    keys: [Key; Control::ALL.len()],
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self {
            keys: Control::ALL.map(Control::default_key),
        }
    }
}

impl KeyBindings {
    pub(crate) fn key(&self, control: Control) -> Key {
        self.keys[control as usize]
    }

    pub(crate) fn bind(
        &mut self,
        control: Control,
        key: Key,
    ) -> Result<Option<Control>, &'static str> {
        if let Some(reason) = unavailable_key_reason(key) {
            return Err(reason);
        }

        let index = control as usize;
        if let Some(other) = self.keys.iter().position(|&existing| existing == key) {
            if other != index {
                self.keys.swap(index, other);
                return Ok(Some(Control::ALL[other]));
            }
        } else {
            self.keys[index] = key;
        }
        Ok(None)
    }

    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        match crate::app_state::read_config_text(path) {
            Ok(contents) => Self::parse(&contents).map_err(|error| {
                format!("Invalid keyboard settings in {}: {error}", path.display())
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                for ancestor in path.ancestors().skip(1) {
                    if ancestor.as_os_str().is_empty() {
                        continue;
                    }
                    match fs::metadata(ancestor) {
                        Ok(metadata) if metadata.is_dir() => break,
                        Ok(_) => {
                            return Err(format!(
                                "Cannot use keyboard settings path {}: {} is not a directory",
                                path.display(),
                                ancestor.display()
                            ));
                        }
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(error) => {
                            return Err(format!(
                                "Could not inspect keyboard settings directory {}: {error}",
                                ancestor.display()
                            ));
                        }
                    }
                }
                Ok(Self::default())
            }
            Err(error) => Err(format!(
                "Could not read keyboard settings from {}: {error}",
                path.display()
            )),
        }
    }

    fn parse(contents: &str) -> Result<Self, String> {
        let mut bindings = Self::default();
        let mut seen = [false; Control::ALL.len()];
        let mut seen_version = false;

        for (index, line) in contents.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (name, value) = line
                .split_once('=')
                .ok_or_else(|| format!("line {} must contain '='", index + 1))?;
            let name = name.trim();
            let value = value.trim();
            if name == "version" {
                if seen_version || value != "1" {
                    return Err(format!("line {} has an invalid version", index + 1));
                }
                seen_version = true;
                continue;
            }

            let control = Control::ALL
                .into_iter()
                .find(|control| control.label() == name)
                .ok_or_else(|| format!("line {} has unknown control '{name}'", index + 1))?;
            let control_index = control as usize;
            if seen[control_index] {
                return Err(format!("line {} repeats control '{name}'", index + 1));
            }
            let key = Key::from_name(value)
                .ok_or_else(|| format!("line {} has unknown key '{value}'", index + 1))?;
            if let Some(reason) = unavailable_key_reason(key) {
                return Err(format!("line {}: {reason}", index + 1));
            }
            if Control::ALL
                .into_iter()
                .any(|other| seen[other as usize] && bindings.key(other) == key)
            {
                return Err(format!(
                    "line {} assigns {} to more than one control",
                    index + 1,
                    key.name()
                ));
            }
            bindings.keys[control_index] = key;
            seen[control_index] = true;
        }

        if !seen_version {
            return Err("missing settings version".to_owned());
        }
        if let Some(control) = Control::ALL
            .into_iter()
            .find(|control| !seen[*control as usize])
        {
            return Err(format!("missing control '{}'", control.label()));
        }
        Ok(bindings)
    }

    fn serialize(&self) -> String {
        let mut contents = String::from("# Game.com keyboard controls\nversion=1\n");
        for control in Control::ALL {
            contents.push_str(control.label());
            contents.push('=');
            contents.push_str(self.key(control).name());
            contents.push('\n');
        }
        contents
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        crate::settings::write_atomic(path, self.serialize().as_bytes())
    }
}

pub(crate) fn unavailable_key_reason(key: Key) -> Option<&'static str> {
    match key {
        Key::Escape => Some("Escape cancels remapping and cannot be assigned."),
        Key::Tab => Some("Tab is reserved for navigating the interface."),
        Key::F2 | Key::F3 | Key::F5 | Key::F10 => {
            Some("F2, F3, F5 and F10 are reserved for the debugger.")
        }
        Key::F6 | Key::F9 => Some("F6 and F9 are reserved for save states."),
        Key::F7 => Some("F7 is reserved for opening the Colourizer."),
        Key::F8 => Some("F8 is reserved for keyboard typing."),
        Key::F11 => Some("F11 is reserved for fullscreen."),
        Key::Backspace => Some("Backspace is reserved for rewinding."),
        Key::Backtick => Some("` is reserved for fast-forward."),
        Key::F1 | Key::F12 => Some("F1 and F12 are reserved for slow motion and frame advance."),
        Key::Copy | Key::Cut | Key::Paste => Some("Choose a physical keyboard key."),
        _ => None,
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Capture {
    Key(Key),
    Cancel,
    Rejected(&'static str),
}

pub(crate) const SINGLE_KEY_REASON: &str = "Choose one key without Shift, Ctrl, Alt or Command.";

pub(crate) fn capture_key(events: &[Event]) -> Option<Capture> {
    events.iter().find_map(|event| {
        if matches!(event, Event::Copy | Event::Cut | Event::Paste(_)) {
            return Some(Capture::Rejected(SINGLE_KEY_REASON));
        }
        let Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        Some(if *key == Key::Escape {
            Capture::Cancel
        } else if !modifiers.is_none() {
            Capture::Rejected(SINGLE_KEY_REASON)
        } else if let Some(reason) = unavailable_key_reason(*key) {
            Capture::Rejected(reason)
        } else {
            Capture::Key(*key)
        })
    })
}

pub(crate) fn shortcut_pressed(events: &[Event], key: Key) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            Event::Key {
                key: event_key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if *event_key == key && modifiers.is_none()
        )
    })
}

#[derive(Default)]
pub(crate) struct KeyboardState {
    held: BTreeMap<Key, Key>,
    /// Keyboard typing is on: keys that produce text type on the cart's
    /// on-screen keyboard instead of pressing buttons.
    pub(crate) typing: bool,
}

impl KeyboardState {
    pub(crate) fn update(
        &mut self,
        input: &egui::InputState,
        enabled: bool,
        bindings: &KeyBindings,
    ) -> u16 {
        if !enabled || !input.focused {
            self.held.clear();
            return 0;
        }

        for event in &input.events {
            match event {
                Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    ..
                } => {
                    self.held.insert(physical_key.unwrap_or(*key), *key);
                }
                Event::Key {
                    key,
                    physical_key,
                    pressed: false,
                    ..
                } => {
                    self.held.remove(&physical_key.unwrap_or(*key));
                }
                Event::WindowFocused(false) => self.held.clear(),
                _ => {}
            }
        }

        Control::ALL
            .into_iter()
            .filter(|&control| {
                let key = bindings.key(control);
                !(self.typing && crate::typing::is_typing_key(key))
                    && self.held.values().any(|&held| held == key)
            })
            .fold(0, |buttons, control| buttons | control.mask())
    }
}

/// The file that makes the app portable (tools/package/portable.txt).
const PORTABLE_MARKER: &str = "portable.txt";

/// With `portable.txt` beside the exe, settings, saves, logs and crash
/// reports are all kept in `settings/` beside it instead of the profile.
fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join(PORTABLE_MARKER)
        .is_file()
        .then(|| dir.join("settings"))
}

/// `controls.txt` in the app's configuration folder; the other files the
/// app keeps go beside it.
pub(crate) fn settings_path() -> Result<PathBuf, String> {
    if let Some(dir) = portable_dir() {
        return Ok(dir.join("controls.txt"));
    }
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("APPDATA is not an absolute path; keyboard controls cannot be saved.")?;

    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("Library").join("Application Support"))
        .ok_or("HOME is not an absolute path; keyboard controls cannot be saved.")?;

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(".config"))
        })
        .ok_or("No configuration directory was found; keyboard controls cannot be saved.")?;

    // Newest name first; the others are the emulator's earlier names.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let (app_dir, old_app_dirs) = ("COMplete", ["Game.comPLETE", "Game.com Emulator"]);
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let (app_dir, old_app_dirs) = ("complete-gamecom", ["gamecomplete", "gamecom-emulator"]);

    Ok(migrate_app_dir(&base, &old_app_dirs, app_dir).join("controls.txt"))
}

/// Moves the settings folder from one of the emulator's old names (the first
/// found, newest first) to its current one the first time it starts after a
/// rename. If the move fails, the old folder is used as is so no settings are
/// lost.
fn migrate_app_dir(base: &std::path::Path, old_names: &[&str], new_name: &str) -> PathBuf {
    let new_dir = base.join(new_name);
    if new_dir.exists() {
        return new_dir;
    }
    let Some(old_dir) = old_names
        .iter()
        .map(|name| base.join(name))
        .find(|dir| dir.is_dir())
    else {
        return new_dir;
    };
    match std::fs::rename(&old_dir, &new_dir) {
        Ok(()) => new_dir,
        Err(error) => {
            eprintln!(
                "could not move settings from {} to {}: {error}; using the old folder",
                old_dir.display(),
                new_dir.display()
            );
            old_dir
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn key_event(key: Key, pressed: bool, repeat: bool, modifiers: egui::Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat,
            modifiers,
        }
    }

    fn input(events: Vec<Event>, focused: bool) -> egui::InputState {
        let mut input = egui::InputState::default();
        input.events = events;
        input.focused = focused;
        input
    }

    #[test]
    fn defaults_are_unique_and_cover_every_button() {
        let bindings = KeyBindings::default();
        let keys: BTreeSet<_> = Control::ALL
            .into_iter()
            .map(|control| bindings.key(control))
            .collect();
        let mask = Control::ALL
            .into_iter()
            .fold(0, |mask, control| mask | control.mask());
        assert_eq!(keys.len(), Control::ALL.len());
        assert_eq!(mask, (1 << Control::ALL.len()) - 1);
        assert_eq!(bindings.key(Control::A), Key::Z);
        assert_eq!(bindings.key(Control::B), Key::X);
        assert_eq!(bindings.key(Control::C), Key::A);
        assert_eq!(bindings.key(Control::D), Key::S);
        for control in Control::ALL {
            let mut keyboard = KeyboardState::default();
            let event = key_event(bindings.key(control), true, false, egui::Modifiers::NONE);
            assert_eq!(
                keyboard.update(&input(vec![event], true), true, &bindings),
                control.mask(),
                "control: {control:?}"
            );
        }
    }

    #[test]
    fn rebinding_swaps_duplicate_keys_and_rejects_reserved_keys() {
        let mut bindings = KeyBindings::default();
        assert_eq!(bindings.bind(Control::A, Key::X), Ok(Some(Control::B)));
        assert_eq!(bindings.key(Control::A), Key::X);
        assert_eq!(bindings.key(Control::B), Key::Z);
        assert_eq!(bindings.bind(Control::B, Key::Q), Ok(None));
        assert_eq!(bindings.key(Control::B), Key::Q);
        let before = bindings.clone();
        for key in [
            Key::Escape,
            Key::Tab,
            Key::F2,
            Key::F3,
            Key::F5,
            Key::F6,
            Key::F7,
            Key::F9,
            Key::F10,
            Key::F11,
            Key::Backspace,
        ] {
            assert!(bindings.bind(Control::A, key).is_err());
            assert_eq!(bindings, before);
        }
    }

    #[test]
    fn every_assignable_key_round_trips() {
        for &key in Key::ALL {
            if unavailable_key_reason(key).is_none() {
                let mut bindings = KeyBindings::default();
                bindings.bind(Control::A, key).unwrap();
                assert_eq!(
                    KeyBindings::parse(&bindings.serialize()),
                    Ok(bindings),
                    "key: {key:?}"
                );
            }
        }
    }

    #[test]
    fn invalid_or_incomplete_settings_are_rejected() {
        let valid = KeyBindings::default().serialize();
        for invalid in [
            valid.replace("version=1", "version=2"),
            valid.replace("A=Z\n", ""),
            valid.replace("A=Z", "A=F5"),
            valid.replace("A=Z", "A=NotAKey"),
            valid.replace("A=Z", "A=X"),
            format!("{valid}A=Z\n"),
            format!("{valid}Unknown=Q\n"),
            format!("{valid}not a binding\n"),
        ] {
            assert!(KeyBindings::parse(&invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn old_settings_folder_is_moved_to_the_new_name_once() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "gamecom-migrate-test-{}-{unique}",
            std::process::id()
        ));

        // Nothing to migrate: the new folder is returned without creating it.
        assert_eq!(migrate_app_dir(&base, &["old"], "new"), base.join("new"));
        assert!(!base.join("new").exists());

        // The old folder and its files move to the new name.
        std::fs::create_dir_all(base.join("old")).unwrap();
        std::fs::write(base.join("old").join("controls.txt"), "a=q").unwrap();
        assert_eq!(migrate_app_dir(&base, &["old"], "new"), base.join("new"));
        assert!(!base.join("old").exists());
        assert_eq!(
            std::fs::read_to_string(base.join("new").join("controls.txt")).unwrap(),
            "a=q"
        );

        // A new folder that already exists is never replaced by an old one.
        std::fs::create_dir_all(base.join("old")).unwrap();
        std::fs::write(base.join("old").join("controls.txt"), "stale").unwrap();
        assert_eq!(migrate_app_dir(&base, &["old"], "new"), base.join("new"));
        assert_eq!(
            std::fs::read_to_string(base.join("new").join("controls.txt")).unwrap(),
            "a=q"
        );
        assert!(base.join("old").exists());

        // Of several old names, the first that exists moves.
        let other = base.join("other");
        assert_eq!(migrate_app_dir(&other, &["older", "oldest"], "new"), other.join("new"));
        std::fs::create_dir_all(other.join("oldest")).unwrap();
        assert_eq!(migrate_app_dir(&other, &["older", "oldest"], "new"), other.join("new"));
        assert!(other.join("new").is_dir() && !other.join("oldest").exists());

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn settings_are_saved_reloaded_reset_and_write_errors_are_reported() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "gamecom-controls-test-{}-{unique}",
            std::process::id()
        ));
        let path = directory.join("controls.txt");
        assert_eq!(KeyBindings::load(&path), Ok(KeyBindings::default()));

        let mut bindings = KeyBindings::default();
        bindings.bind(Control::A, Key::Q).unwrap();
        bindings.bind(Control::Up, Key::W).unwrap();
        bindings.save(&path).unwrap();
        assert_eq!(KeyBindings::load(&path), Ok(bindings));

        let defaults = KeyBindings::default();
        defaults.save(&path).unwrap();
        assert_eq!(KeyBindings::load(&path), Ok(defaults.clone()));
        let error = defaults.save(&path.join("controls.txt")).unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::NotFound);

        fs::write(&path, "version=1\nA=F5\n").unwrap();
        assert!(KeyBindings::load(&path).is_err());
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&directory).unwrap();
    }

    #[test]
    fn capture_ignores_repeats_and_releases_and_reports_conflicts() {
        let none = egui::Modifiers::NONE;
        assert_eq!(
            capture_key(&[
                key_event(Key::Q, false, false, none),
                key_event(Key::Q, true, true, none)
            ]),
            None
        );
        assert_eq!(
            capture_key(&[key_event(Key::Escape, true, false, none)]),
            Some(Capture::Cancel)
        );
        assert!(matches!(
            capture_key(&[key_event(Key::F5, true, false, none)]),
            Some(Capture::Rejected(_))
        ));
        assert!(matches!(
            capture_key(&[key_event(Key::Q, true, false, egui::Modifiers::CTRL)]),
            Some(Capture::Rejected(_))
        ));
        assert_eq!(
            capture_key(&[Event::Paste("example".to_owned())]),
            Some(Capture::Rejected(SINGLE_KEY_REASON))
        );
        assert_eq!(
            capture_key(&[key_event(Key::Q, true, false, none)]),
            Some(Capture::Key(Key::Q))
        );
        assert!(shortcut_pressed(
            &[key_event(Key::F5, true, false, none)],
            Key::F5
        ));
        assert!(!shortcut_pressed(
            &[key_event(Key::F5, true, true, none)],
            Key::F5
        ));
        assert!(!shortcut_pressed(
            &[key_event(Key::F5, true, false, egui::Modifiers::CTRL)],
            Key::F5
        ));
    }

    #[test]
    fn typing_mode_keeps_text_keys_off_the_buttons() {
        let bindings = KeyBindings::default();
        let mut keyboard = KeyboardState {
            typing: true,
            ..Default::default()
        };
        let none = egui::Modifiers::NONE;
        let press = input(
            vec![
                key_event(Key::ArrowLeft, true, false, none),
                key_event(Key::Z, true, false, none),
                key_event(Key::Enter, true, false, none),
            ],
            true,
        );
        assert_eq!(keyboard.update(&press, true, &bindings), button::LEFT);
        keyboard.typing = false;
        assert_eq!(
            keyboard.update(&input(vec![], true), true, &bindings),
            button::LEFT | button::A | button::MENU
        );
    }

    #[test]
    fn held_buttons_follow_bindings_and_clear_when_input_is_blocked() {
        let mut bindings = KeyBindings::default();
        bindings.bind(Control::A, Key::Q).unwrap();
        let mut keyboard = KeyboardState::default();
        let none = egui::Modifiers::NONE;
        let press = input(
            vec![
                key_event(Key::ArrowUp, true, false, none),
                key_event(Key::Q, true, false, none),
            ],
            true,
        );
        assert_eq!(
            keyboard.update(&press, true, &bindings),
            button::UP | button::A
        );
        assert_eq!(
            keyboard.update(&input(vec![], true), true, &bindings),
            button::UP | button::A
        );
        assert_eq!(
            keyboard.update(
                &input(vec![key_event(Key::Q, false, false, none)], true),
                true,
                &bindings
            ),
            button::UP
        );
        assert_eq!(keyboard.update(&input(vec![], true), false, &bindings), 0);
        assert_eq!(
            keyboard.update(
                &input(vec![key_event(Key::ArrowUp, true, true, none)], true),
                true,
                &bindings
            ),
            0
        );
        assert_eq!(
            keyboard.update(&press, true, &bindings),
            button::UP | button::A
        );
        assert_eq!(keyboard.update(&input(vec![], false), true, &bindings), 0);
        assert_eq!(keyboard.update(&input(vec![], true), true, &bindings), 0);
    }

    #[test]
    fn key_release_uses_physical_identity_when_the_logical_key_changes() {
        let mut bindings = KeyBindings::default();
        bindings.bind(Control::A, Key::Slash).unwrap();
        let mut keyboard = KeyboardState::default();
        let press = key_event(Key::Slash, true, false, egui::Modifiers::NONE);
        assert_eq!(
            keyboard.update(&input(vec![press], true), true, &bindings),
            button::A
        );
        let release = Event::Key {
            key: Key::Questionmark,
            physical_key: Some(Key::Slash),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        };
        assert_eq!(
            keyboard.update(&input(vec![release], true), true, &bindings),
            0
        );
    }
}
