//! Hashes the source a fixture's end state depends on. `build.rs` includes this
//! file to embed the hash, and `fixture.rs` uses it to check the embedded one.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};

/// Whole crates, so new code in them cannot be missed, and the gc-cli files
/// that turn a fixture's file into a running machine. A new gc-cli file that
/// affects how a fixture runs must be added here.
pub const SOURCES: &[&str] = &[
    "../gc-core/src",
    "../gc-enhance/src",
    "../gc-host/src",
    // Features, dependencies and build settings.
    "../../Cargo.toml",
    "../../Cargo.lock",
    "../gc-core/Cargo.toml",
    "../gc-enhance/Cargo.toml",
    "../gc-host/Cargo.toml",
    "Cargo.toml",
    "src/args.rs",
    "src/cmd/check/setup.rs",
    "src/fixture.rs",
    "src/harness.rs",
    "src/roms.rs",
    "src/source_hash.rs",
];

/// Adds the files at or under `path` to `out`, without test modules.
fn collect(path: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if path.is_file() {
        out.push(path.to_owned());
        return Ok(());
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?.path();
        if !matches!(entry.file_name().and_then(|n| n.to_str()), Some("tests" | "tests.rs")) {
            collect(&entry, out)?;
        }
    }
    Ok(())
}

/// The hash of [`SOURCES`], which are relative to the gc-cli crate at `root`.
pub fn source_hash(root: &Path) -> io::Result<String> {
    let mut hasher = DefaultHasher::new();
    for source in SOURCES {
        let mut files = Vec::new();
        collect(&root.join(source), &mut files)?;
        files.sort();
        for file in files {
            file.strip_prefix(root).unwrap_or(&file).hash(&mut hasher);
            fs::read(&file)?.hash(&mut hasher);
        }
    }
    Ok(format!("{:016x}", hasher.finish()))
}
