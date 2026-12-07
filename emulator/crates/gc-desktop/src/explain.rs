//! Plain-language errors (PLAN item 33): what went wrong with a BIOS,
//! cartridge or save-state file, in words a player can act on, ending with
//! the next step to take. Each message is meant to follow a prefix such as
//! "Could not load the cartridge: ". Paths, CRCs and the system's own error
//! text stay in, for anyone who needs to look further.

use std::io;
use std::path::Path;

use gc_core::bios::BiosError;
use gc_core::cart::{CartError, VALID_SIZES};
use gc_core::savestate::{self, CartId, StateError};

/// A size, exactly: "4 KiB", "1.75 MiB", or "2,097,664 bytes" when it is
/// not a whole number of KiB, so a near miss never looks like a valid size.
pub(crate) fn size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    if bytes >= MIB && bytes.is_multiple_of(MIB / 4) {
        let text = format!("{:.2}", bytes as f64 / MIB as f64);
        let text = text.trim_end_matches('0').trim_end_matches('.');
        format!("{text} MiB")
    } else if bytes >= KIB && bytes.is_multiple_of(KIB) {
        format!("{} KiB", bytes / KIB)
    } else {
        format!("{} bytes", thousands(bytes))
    }
}

/// `1234567` as "1,234,567".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What went wrong reading `path`, ending with what to do. `what` names the
/// kind of file the player chose ("BIOS file", "cartridge").
fn unreadable(path: &Path, error: &io::Error, what: &str) -> String {
    if path.is_dir() {
        return format!(
            "{} is a folder, not a {what}. Choose the {what} inside it.",
            path.display()
        );
    }
    match error.kind() {
        io::ErrorKind::NotFound => format!(
            "{} does not exist (it may have been moved or deleted). Choose the {what} again.",
            path.display()
        ),
        io::ErrorKind::NotADirectory => format!(
            "{} is a file, not a folder. Choose the folder that holds the {what}s.",
            path.display()
        ),
        io::ErrorKind::PermissionDenied => format!(
            "{} could not be opened: another app may be using it, or your account cannot \
             read it ({error}). Check the file, then try again.",
            path.display()
        ),
        _ => format!(
            "{} could not be read ({error}). Check the file, then try again.",
            path.display()
        ),
    }
}

/// A BIOS that could not be loaded, and what to do about it. `files` are
/// the internal and external files tried, when the caller knows them.
pub(crate) fn bios(error: &BiosError, files: Option<(&Path, &Path)>) -> String {
    match error {
        BiosError::Io(path, error) => unreadable(path, error, "BIOS file"),
        BiosError::BadSize {
            what,
            expected,
            actual,
        } => {
            let file = files
                .map(|(internal, external)| {
                    if *what == "internal" {
                        internal
                    } else {
                        external
                    }
                })
                .map(|path| format!(" ({})", path.display()))
                .unwrap_or_default();
            format!(
                "the {what} BIOS file{file} is {}, but it should be {}. Choose the right \
                 file, or a fresh copy of the BIOS.",
                size(*actual as u64),
                size(*expected as u64)
            )
        }
        BiosError::NotFound { dir, what } => format!(
            "there is no {what} BIOS file in {}. Choose the BIOS files, or a folder that \
             holds both.",
            dir.display()
        ),
    }
}

/// A cartridge file that could not be loaded, and what to do about it.
pub(crate) fn cart(path: &Path, error: &CartError) -> String {
    match error {
        CartError::BadSize(bytes) => {
            let sizes: Vec<String> = VALID_SIZES.iter().map(|&n| size(n as u64)).collect();
            let (last, rest) = sizes.split_last().expect("there are cartridge sizes");
            format!(
                "{} is {}, which is not the size of a Game.com cartridge ({} or {last}). \
                 Choose a .tgc file dumped from a cartridge.",
                path.display(),
                size(*bytes as u64),
                rest.join(", ")
            )
        }
        CartError::Io(error) => unreadable(path, error, "cartridge"),
    }
}

/// A cartridge in a save state's machine, for messages.
fn describe_cart(cart: &CartId) -> String {
    format!(
        "the {} cartridge with CRC32 {:08X}",
        size(cart.file_size as u64),
        cart.crc
    )
}

/// A save state that could not be loaded, and what to do about it.
pub(crate) fn state(error: &StateError) -> String {
    match error {
        StateError::Io(error) if error.kind() == io::ErrorKind::NotFound => {
            "the file does not exist (it may have been moved or deleted). Choose another state."
                .to_owned()
        }
        StateError::Io(error) => {
            format!("the file could not be read ({error}). Check the file, then try again.")
        }
        StateError::NotAState => {
            "that file is not a Game.com save state. Choose a .gcs file saved by Game.comPLETE."
                .to_owned()
        }
        StateError::UnsupportedVersion(version) if *version > savestate::VERSION => format!(
            "it was saved by a newer version of Game.comPLETE (format {version}). Update the \
             app to load it."
        ),
        StateError::UnsupportedVersion(version) => format!(
            "it was saved by an old version of Game.comPLETE (format {version}) that this one \
             cannot read. Load a newer save."
        ),
        // A length field past the end means a damaged state, not another file.
        StateError::TooLarge(_) | StateError::Truncated | StateError::Corrupt => {
            "the save is damaged. Load another slot or an earlier save.".to_owned()
        }
        StateError::Invalid(why) => {
            format!("the save is damaged ({why}). Load another slot or an earlier save.")
        }
        StateError::BiosMismatch { state, current } => format!(
            "it was saved with a different BIOS (CRC32 {:08X} and {:08X}; {:08X} and {:08X} \
             is loaded). Load that BIOS under File > BIOS, then load the state again.",
            state.0, state.1, current.0, current.1
        ),
        StateError::CartMismatch {
            slot,
            state,
            current,
        } => {
            let slot = slot + 1;
            match (state, current) {
                (Some(saved), Some(now)) => format!(
                    "it was saved with {} in slot {slot}, and {} is in it now. Insert the \
                     cartridge it was saved with, then load the state again.",
                    describe_cart(saved),
                    describe_cart(now)
                ),
                (Some(saved), None) => format!(
                    "it was saved with {} in slot {slot}, which is empty now. Insert that \
                     cartridge, then load the state again.",
                    describe_cart(saved)
                ),
                (None, Some(now)) => format!(
                    "it was saved with slot {slot} empty, and {} is in it now. Eject that \
                     cartridge, then load the state again.",
                    describe_cart(now)
                ),
                (None, None) => format!(
                    "it was saved with a different cartridge setup in slot {slot}. Insert \
                     the cartridges it was saved with, then load the state again."
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn sizes_are_exact() {
        assert_eq!(size(300), "300 bytes");
        assert_eq!(size(4096), "4 KiB");
        assert_eq!(size(4097), "4,097 bytes", "a near miss is not rounded");
        assert_eq!(size(256 * 1024), "256 KiB");
        assert_eq!(size(768 * 1024), "768 KiB");
        assert_eq!(size(1792 * 1024), "1.75 MiB");
        assert_eq!(size(2 * 1024 * 1024), "2 MiB");
        assert_eq!(size(2 * 1024 * 1024 + 512), "2,097,664 bytes");
        assert_eq!(size(1_048_575), "1,048,575 bytes");
    }

    #[test]
    fn errors_say_what_happened_and_what_to_do() {
        // The core says "internal" or "external".
        let message = bios(
            &BiosError::BadSize {
                what: "internal",
                expected: 4096,
                actual: 262_144,
            },
            Some((Path::new("a.bin"), Path::new("b.bin"))),
        );
        assert_eq!(
            message,
            "the internal BIOS file (a.bin) is 256 KiB, but it should be 4 KiB. Choose the \
             right file, or a fresh copy of the BIOS."
        );

        // A size inside the old "32 KiB to 2 MiB" wording but not a real size.
        let message = cart(Path::new("notes.tgc"), &CartError::BadSize(64 * 1024));
        assert!(
            message.starts_with("notes.tgc is 64 KiB, which is not"),
            "{message}"
        );
        assert!(
            message.contains("(32 KiB, 256 KiB, 512 KiB, 1 MiB, 1.75 MiB or 2 MiB)"),
            "{message}"
        );

        let gone = io::Error::from(io::ErrorKind::NotFound);
        let message = cart(&PathBuf::from("x.tgc"), &CartError::Io(gone));
        assert!(message.starts_with("x.tgc does not exist"), "{message}");

        // A folder named as a file says so, whatever the OS error.
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let message = bios(&BiosError::Io(std::env::temp_dir(), denied), None);
        assert!(
            message.contains("is a folder, not a BIOS file"),
            "{message}"
        );

        let id = CartId {
            crc: 0x1234_5678,
            file_size: 512 * 1024,
        };
        let message = state(&StateError::CartMismatch {
            slot: 0,
            state: Some(id),
            current: None,
        });
        assert!(
            message.contains("the 512 KiB cartridge with CRC32 12345678 in slot 1, which is empty"),
            "{message}"
        );
        let message = state(&StateError::CartMismatch {
            slot: 1,
            state: None,
            current: Some(id),
        });
        assert!(
            message.contains("slot 2 empty") && message.contains("Eject that cartridge"),
            "{message}"
        );
        assert!(state(&StateError::UnsupportedVersion(savestate::VERSION + 1)).contains("newer"));
        assert!(state(&StateError::TooLarge(1 << 40)).contains("damaged"));
        assert!(state(&StateError::Invalid("bank 3".into())).contains("(bank 3)"));
    }
}
